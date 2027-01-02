//! Chat turns: starting (or resuming) the background session, pasting the
//! prompt, following slash commands, stopping, and noticing a turn Claude
//! Code ended without saying so.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use serde_json::{Value, json};

use crate::cli::accounts::SessAccount;
use crate::cli::bg::{self, Started, Trusting};
use crate::cli::config::{Config, NS, PROVIDER};
use crate::cli::folder::{Start, attach_command, start_step};
use crate::cli::pane::{self, Entered, Pane};
use crate::cli::put_back::Typed;
use crate::cli::sess::{LAUNCH_VERSION, LastEnd, Launch, Left, Sess, Turn, Want};
use crate::cli::util::{now_ms, sleep_ms};
use crate::cli::worker::Worker;

/// What a session is told about iii, in its system prompt: adapted from
/// acp-client's note to its agents.
pub(crate) const III_NOTE: &str = r#"[Note from iii, the workspace this conversation runs in. The person did not write this note.]
The `iii` command line tool is on your PATH, and `III_URL` in your shell points it at this workspace's engine.
- Call a function: `iii call <function::id> key=value`, or `--json '{"key": "value"}'`.
- Find functions: `iii call engine::functions::list search=<words>` (or `prefix=<worker>::`). List workers: `iii call engine::workers::list`.
- See what a function takes: `iii call engine::functions::info function_id=<function::id>`.
- This conversation's iii session id is in `$III_SESSION_ID` (its harness in `$III_HARNESS_ID`): pass it as `session_id` where a function asks for this conversation. A command with a variable in it may ask the person every time: read the id once with `printenv III_SESSION_ID` and write it out.
- Name another chat in your reply as @session(id="<its iii session id>"), never by a bare or guessed id: the person sees its title and can open it.
- When the `canvas::` functions exist, show screens on a canvas before you build them: the person sees them side by side in the iii app, plays them and writes notes on them, and the notes come to you as a message. Do it when they ask for a design, a prototype, a mockup or a new UI, or speak of a canvas. First read how to pull from one and save to it: `iii call directory::skills::get id=canvas`, then `id=canvas/craft`; with no guide there, `iii call engine::functions::list prefix=canvas::`. `canvas::notes::read` takes the person's notes: never call it for a look. Give your `session_id`, written out, in every `canvas::` call: without it the call counts as the person's, and their notes don't reach you.
- Write to the agent of another conversation, when its work touches yours: `iii call harness::tell --json '{"to": "<its id>", "message": "..."}'`, as a command of its own. `iii call harness::peers` lists the last active ones of this project, with `all=true` of every one; `search=<words>` finds the others. iii adds which conversation writes. The reply comes to you as a message in this conversation: never poll for it.
- Never restart `provider-claude-code` or the whole project, nor run `compose::update`, `compose::down` or `compose::stop`: that can end this conversation.
- Use this engine unless the person asks for another, and never start one on your own. For another project's engine, run that command with `env -u III_URL`.
Use these only when the person's request is about iii or needs one of its functions.
In every reply, link each file you name by its absolute path, with the line if you know it, so the person can open it: [retry.ts:47](/abs/path/retry.ts:47), a range as :47-51, a space as %20."#;

const READY_TIMEOUT_MS: u64 = if cfg!(test) { 1_500 } else { 45_000 };
/// How long a prompt on the screen may stay without the input on
/// ([`Pane::reads_input`]) before the message is typed all the same: a
/// Claude Code that never says so still gets it.
const INPUT_WAIT_MS: u64 = if cfg!(test) { 1_000 } else { 10_000 };
/// How old a turn whose prompt Claude Code has not shown is before
/// `liveness` asks the daemon whether its session still runs.
const HELD_PROMPT_MS: u64 = if cfg!(test) { 1 } else { 60_000 };
/// How often it asks then.
const ALIVE_CHECK_MS: u64 = if cfg!(test) { 1 } else { 30_000 };
/// What a retried turn types: Claude Code goes on from its own transcript,
/// where the failed request's prompt still is.
pub const RETRY_PROMPT: &str = "continue";
/// The code of the Chat's row for a turn that failed for a reason of the
/// worker's own, which has no code of its own.
const TURN_FAILED_CODE: &str = "harness_turn_failed";
/// Why a message was not typed ([`Entered::Untyped`]).
pub const THEIR_WORDS: &str = "Other words stand in the prompt of Claude Code's terminal since it showed a dialog, so your message was not typed behind them. Send or clear them there, then send your message again.";
/// The same, of one that the next turn types (`behind.rs`).
const THEIR_WORDS_FIRST: &str = "Other words stand in the prompt of Claude Code's terminal since it showed a dialog, so your message was not typed behind them. Send or clear them there: it still waits, and goes before your next one.";
const CANCEL_GRACE_MS: u64 = if cfg!(test) { 1_000 } else { 8_000 };
/// How long a turn's end waits for its cards to be withdrawn. With
/// `CANCEL_GRACE_MS` it stays under the harness's 15 s deadline for a Stop.
const WITHDRAW_WAIT_MS: u64 = 3_000;
/// How long apart a turn's end that did not reach the harness is sent
/// again; the last pause repeats until the harness answers.
const REPORT_RETRY_MS: [u64; 6] = [1_000, 2_000, 5_000, 10_000, 20_000, 30_000];
/// A slash command that wrote nothing to the transcript in this long opened a screen.
const SLASH_GRACE_MS: u64 = 6_000;
/// A turn whose session sits idle at the prompt this long, with nothing new, ended without telling us.
const IDLE_END_MS: u64 = 30_000;
/// How long the start waits for the harness to resume the turns it left
/// running, and how often it asks.
const HARNESS_WAIT_MS: u64 = 30_000;
const HARNESS_POLL_MS: u64 = 500;
/// How long after the start a turn Claude Code does not run waits for the
/// harness to hand it over, before it is reported ended.
const HAND_OVER_MS: u64 = if cfg!(test) { 300 } else { 3_000 };
/// When a relay the last run left `applying` is surely `failed`: the harness
/// calls it so 2 minutes after its last word.
const LEFT_RELAYS_MS: u64 = 150_000;
/// The idempotency key of a wake's send (and its marker in `Sess::external`).
const WAKE_PREFIX: &str = "cc_wake_";
/// How long after Claude Code's sign-in error a wake's turn ends (D396):
/// a last line of it may still come.
const WAKE_FAILURE_END_MS: u64 = if cfg!(test) { 300 } else { 1_500 };

/// Whom a launch is for ([`Worker::ensure_claude_for`]), whose `want` it
/// starts Claude Code with.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Owner<'a> {
    /// The turn it was started for (`run_turn`'s, or the one that answered
    /// a trust card): every check is about it.
    Turn(&'a str),
    /// No turn: a trust card answered on the card, the wake it opens next.
    /// A message's turn that runs by the launch's checks starts Claude Code
    /// with its own `want`, so this one starts nothing.
    Wake,
    /// The turn running when the launch begins, if any.
    Current,
}

#[derive(Debug)]
pub enum EnsureError {
    /// The folder is not trusted: what Claude Code said of it.
    NotTrusted(String),
    Failed(String),
    /// Claude Code cannot run without permission questions here (`skip.rs`):
    /// the turn fails with `harness.skip_permissions_refused`.
    Refused(String),
    /// A turn that runs again after a sign-in error did not restart Claude
    /// Code, for the reason it holds: nothing is typed into the process that
    /// refused the sign-in (`accounts.rs`).
    SignInHeld(Held),
    /// A card opened while the launch waited for the prompt, and the turn's
    /// message waits behind it (`behind.rs`), the turn with it.
    Behind,
    /// The turn was stopped (or, for a restart on its sign-in, replaced)
    /// before its launch changed anything: it ends cancelled, if it is
    /// still the running one.
    Stopped,
    /// The global account a turn runs again on after a sign-in error has no
    /// sign-in by the time Claude Code would restart on it (a switch
    /// meanwhile, say), or tmux could not say: the turn ends on this.
    SignInEnded(crate::cli::accounts::Failure),
}

/// Why a turn that runs again after a sign-in error did not restart Claude
/// Code: what its end says (`Worker::end_held`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    /// Claude Code's daemon lists it at work (a turn of its own, a
    /// sub-agent, a permission prompt, any choice but its sign-in's).
    AtWork,
    /// Claude Code's daemon did not say in time what it does: it did not
    /// answer, or did not list the session while its terminal stayed.
    Unseen,
    /// Stopping it to restart failed, and it may still run.
    Unstopped,
    /// Its daemon lists it idle, but its terminal never showed in time
    /// what it does (nothing drawn, or no client attached).
    Unread,
    /// The launch got to a step only after the wait (another launch of the
    /// conversation, or tmux, took it): tmux's answer about the account,
    /// or Claude Code's start with no session to stop.
    Late,
    /// The pinned account changed place during the restart: it became the
    /// global one, or stopped being it (another account did), between the
    /// turn's end and the launch, or before the conversation moved, or
    /// before Claude Code started. Its sign-in is not where the restart
    /// was to read it.
    Relocated,
}

/// The restart a turn that runs again after a sign-in error asks of its
/// launch (`Worker::run_again`): bound to that turn, so a launch for
/// another one, or for this one once stopped or replaced, restarts nothing.
#[derive(Debug, Clone)]
pub(crate) struct SignInRestart {
    /// The turn that asked for it.
    pub turn_id: String,
    /// The account whose sign-in it restarts on, for its notice: a pinned
    /// one (the launch resolves its folder again by its id). For a
    /// conversation on the global account the launch asks tmux again
    /// which account that is.
    pub label: String,
    /// When its wait for an idle Claude Code ends ([`SIGN_IN_IDLE_MS`]
    /// after the turn's end), in ms: the launch's own look at the session
    /// goes on until then.
    pub until: u64,
    /// The folder the turn's end found the account's sign-in in (`None`:
    /// the slot, the global account's): a pinned account the launch finds
    /// elsewhere changed place during the restart.
    pub home: Option<PathBuf>,
}

impl SignInRestart {
    /// What is left of the wait: each listing of the launch's look is
    /// bounded by it, and past it nothing restarts.
    fn left(&self) -> Duration {
        Duration::from_millis(self.until.saturating_sub(now_ms()))
    }
}

/// How long each look of a restart on its sign-in waits for a client
/// attached anew to draw (the next look reads it again, within the wait).
const RESTART_DRAW_MS: u64 = if cfg!(test) { 500 } else { 1_000 };

/// How a failed start's reason opens: a run again after a sign-in error
/// reads it (`Worker::run_again_after_sign_in`).
const START_FAILED: &str = "Could not start Claude Code: ";

/// What a Chat turn does in the session.
#[derive(Debug)]
enum Plan {
    /// Follows what already runs there: a prompt typed in the terminal, or
    /// output Claude Code started by itself.
    Follow { wake: bool, ended: bool },
    /// Answers the question card Claude Code waits on.
    Answer,
    /// Makes a choice on a held message's card (`message.rs`).
    Held(String, crate::cli::held::Choice),
    /// Its message waits behind a dialog's card, or behind the messages that
    /// do (`behind.rs`). The card to open again in this turn.
    Behind(Option<String>),
    /// Types its message.
    Run,
}

/// Whether `iii` is an executable file on `path`, a PATH. A relative entry is
/// read from `cwd`, as the session's shell reads it.
fn iii_on_path(path: &str, cwd: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::env::split_paths(path).any(|dir| {
        cwd.join(dir)
            .join("iii")
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

/// The PATH the worker gives `claude`.
fn claude_path(config: &Config) -> String {
    crate::cli::config::clean_env(config)
        .into_iter()
        .find_map(|(k, v)| (k == "PATH").then_some(v))
        .unwrap_or_default()
}

/// Whether `arg` is `flag`, alone or with its value after `=`.
fn is_flag(arg: &str, flag: &str) -> bool {
    arg.strip_prefix(flag)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
}

/// Whether the person gives Claude Code its system prompt from a file, which
/// stays alone: nothing can be added to it.
pub(crate) fn has_prompt_file(claude_args: &[String]) -> bool {
    claude_args
        .iter()
        .any(|arg| is_flag(arg, "--append-system-prompt-file"))
}

/// `flags` with `added` in the system prompt. The person's own
/// `--append-system-prompt` keeps its text and gets it after that, so the
/// flag is passed once; their `--append-system-prompt-file` stays alone.
fn with_prompt(mut flags: Vec<String>, added: &str) -> Vec<String> {
    const TEXT: &str = "--append-system-prompt";
    if added.is_empty() || has_prompt_file(&flags) {
        return flags;
    }
    match flags.iter().rposition(|f| is_flag(f, TEXT)) {
        Some(at) => {
            // The text is the next argument, unless the flag holds it (`=`).
            let at = if flags[at] == TEXT { at + 1 } else { at };
            if let Some(text) = flags.get_mut(at) {
                text.push_str(&format!("\n\n{added}"));
            }
        }
        None => flags.extend([TEXT.to_string(), added.to_string()]),
    }
    flags
}

impl Worker {
    // -----------------------------------------------------------------------
    // The background session

    fn launch_flags(
        &self,
        id: &str,
        target: &crate::cli::config::Config,
        cwd: &Path,
        model: Option<&str>,
        effort: Option<&str>,
        skip: bool,
    ) -> Vec<String> {
        // `--settings <file>` first, `harness.claude_args` and the skip flag
        // last (`delegated.rs`).
        let mut permission = self.permission_flags(id, target, cwd, skip);
        let mut flags: Vec<String> = permission.drain(..2).collect();
        if let Some(model) = model {
            flags.extend(["--model".to_string(), model.to_string()]);
        }
        if let Some(effort) = effort {
            flags.extend(["--effort".to_string(), effort.to_string()]);
        }
        flags.extend(permission);
        let mut engine_url = self.config.engine_url.as_deref();
        if engine_url.is_some() && !iii_on_path(&claude_path(target), cwd) {
            tracing::warn!(session = %id, "iii is not on Claude Code's PATH, so the session is not told how to call iii functions");
            engine_url = None;
        }
        // The note for a session that has the engine's address, then what
        // the conversation's client says of it.
        let instructions = self.with(id, |s| s.instructions.clone()).flatten();
        let said: Vec<&str> = engine_url
            .map(|_| III_NOTE)
            .into_iter()
            .chain(instructions.as_deref())
            .collect();
        with_prompt(flags, &said.join("\n\n"))
    }

    /// The attach client of a running session, attaching one when needed
    /// (also in place of a client that left).
    pub(crate) async fn attach(&self, id: &str, bg_id: &str) -> Result<Arc<Pane>, String> {
        if let Some(pane) = self.pane(id).filter(|p| p.id == bg_id && p.alive()) {
            return Ok(pane);
        }
        let kept = self.with(id, |s| s.kept.clone()).unwrap_or_default();
        let pane = Pane::attach(&self.claude_config(id), bg_id, kept).map_err(|e| e.to_string())?;
        self.set_pane(id, Some(pane.clone()));
        Ok(pane)
    }

    /// Starts Claude Code for the conversation, unless its background session
    /// already runs as this turn wants it. Another model or effort from the
    /// Chat's pickers restarts it between turns: Claude Code continues the
    /// conversation in a copy of the session (a new id), and nothing the
    /// person set as a default changes. A session that stopped (Claude Code
    /// stops idle ones after a while) is continued as it was. A session
    /// whose account runs in another folder now moves there (`folder.rs`).
    /// One whose turn wants it with or without `--dangerously-skip-permissions`
    /// otherwise than it started continues under the same Claude session id
    /// with the new flags (`skip.rs`). None of these restarts stops a session
    /// Claude Code is busy in: the turn types into it as it is, and the
    /// restart waits. One that only shows its account's usage limit (an
    /// `idle`, `blocked` job waiting on nothing) is not busy: a move to the
    /// account the person picked happens at the next turn.
    pub async fn ensure_claude(
        self: &Arc<Self>,
        id: &str,
        want: &Want,
    ) -> Result<bool, EnsureError> {
        self.ensure_claude_for(id, want, Owner::Current, None).await
    }

    /// [`Self::ensure_claude`], for the turn that runs again after a
    /// sign-in error when `restart` names it (`Worker::run_again`): Claude
    /// Code restarts even where it runs as the turn wants, so it reads the
    /// sign-in anew. Decided under the launch lock, from what holds then:
    /// the account it runs on, as tmux says now (the global one, or the
    /// pinned one in its folder, where the turn's end found it), signed in
    /// and never in the folder harness.config_dir names (the notice names
    /// it); Claude Code's daemon lists the session idle, or busy only on a
    /// dialog Claude Code shows on a refused sign-in, as its terminal shows
    /// it; and, right before anything of the session changes, before the
    /// conversation moves and again before Claude Code starts, the turn
    /// still runs (not stopped, not replaced), the proxy saw no limit or
    /// account failure for it, and a pinned account's sign-in is still in
    /// the folder it restarts in. A Stop during any of its asks ends the
    /// turn at once. `owner`: whom the `want` is for
    /// ([`Owner`]): every check is about that turn, and one that no longer
    /// runs (stopped, ended, or replaced before its launch began) launches
    /// nothing; a launch for no turn yields to a message's turn.
    pub(crate) async fn ensure_claude_for(
        self: &Arc<Self>,
        id: &str,
        want: &Want,
        owner: Owner<'_>,
        restart: Option<&SignInRestart>,
    ) -> Result<bool, EnsureError> {
        let sign_in = restart.is_some();
        // Before anything starts or is typed: a pinned account without the
        // stream proxy, or a boot that wrote no settings (worker.rs).
        if let Some(reason) = self.launch_refusal(id) {
            return Err(EnsureError::Failed(reason));
        }
        // The turn this launch is for, and its `want`: one replaced before
        // its launch began must not start Claude Code with its settings.
        let asking = restart
            .map(|r| r.turn_id.clone())
            .or_else(|| match owner {
                Owner::Turn(turn_id) => Some(turn_id.to_string()),
                Owner::Wake | Owner::Current => None,
            })
            // One left behind asks for nothing, and ends meanwhile.
            .or_else(|| {
                self.with(id, |s| {
                    let turn = s.turn.as_ref().filter(|t| !t.left);
                    turn.map(|t| t.id.clone())
                })
                .flatten()
            });
        if !matches!(owner, Owner::Current) || restart.is_some() {
            self.launch_still_wanted(id, owner, asking.as_deref())?;
        }
        // The folder the turn's account runs in, signed in as it. One with
        // no folder fails the turn that asked, if it still runs. A restart
        // on its sign-in asks only under the launch's lock, within its wait
        // (below), never for tmux's ordinary 15 seconds before it: the
        // worker's own folder until then.
        // The pinned account whose folder that is: the account in use once
        // Claude Code starts there (D390, `in_use.rs`).
        let mut on_account: Option<String> = None;
        let mut wanted = if restart.is_some() {
            None
        } else {
            let (folder_now, ended) = self
                .watching_stop(id, asking.as_deref(), self.account_place(id))
                .await;
            if ended {
                return Err(EnsureError::Stopped);
            }
            match folder_now {
                Ok((wanted, account)) => {
                    on_account = account;
                    wanted
                }
                // Stopped while tmux was asked: it ends cancelled, on nothing.
                Err(_) if asking.as_deref().is_some_and(|t| self.turn_stopping(id, t)) => {
                    return Err(EnsureError::Stopped);
                }
                Err(failure) => {
                    let message = failure.reason();
                    self.keep_failure(id, asking.as_deref(), failure);
                    return Err(EnsureError::Failed(message));
                }
            }
        };
        let Some(launching) = self.with(id, |s| s.launching.clone()) else {
            return Err(EnsureError::Failed("conversation gone".into()));
        };
        // One launch at a time: a stopped turn's launch can still run when the
        // next turn starts, and each would start a session, the last to end
        // taking the conversation and its pane from the other. The next one
        // finds what the first started.
        let (_launching, ended) = self
            .watching_stop(id, asking.as_deref(), launching.lock())
            .await;
        if ended {
            return Err(EnsureError::Stopped);
        }
        // What a restart on its sign-in runs on, resolved and checked
        // together, as tmux says now (a switch may have come since the
        // turn's end): the pinned account, by its id, in its folder (the
        // slot's while it is global), which must be where the turn's end
        // found it; else whichever account is global, in the worker's own
        // folder (a conversation with no account at all follows it, as
        // `sign_in_end` reads it). It holds a sign-in, and the folder it
        // restarts in is one tmux keeps: never the one harness.config_dir
        // names. tmux that does not answer in time is asked once more,
        // within the wait.
        let mut sign_in_label = restart.map(|r| r.label.clone());
        // A pinned account restarted on: where its sign-in is, asked again
        // before the conversation moves and right before Claude Code starts.
        let mut pinned_place: Option<String> = None;
        if let Some(restart) = restart {
            let pinned = self
                .with(id, |s| {
                    s.account.clone().filter(SessAccount::pinned).map(|a| a.id)
                })
                .flatten();
            // Past the wait (the lock came late), tmux is not asked; an
            // answer after it (or none by then) authorizes nothing.
            if restart.left().is_zero() {
                tracing::info!(session = %id, turn = %restart.turn_id, "the launch got to the restart on its sign-in after the wait: nothing restarts");
                return Err(EnsureError::SignInHeld(Held::Late));
            }
            let (asked, ended) = self
                .watching_stop(
                    id,
                    asking.as_deref(),
                    tokio::time::timeout(
                        restart.left(),
                        self.sign_in_now_asking(pinned.as_deref(), 2),
                    ),
                )
                .await;
            if ended {
                return Err(EnsureError::Stopped);
            }
            let Some(asked) = asked.ok().filter(|_| !restart.left().is_zero()) else {
                tracing::info!(session = %id, turn = %restart.turn_id, "tmux did not say within the wait where the account's sign-in is: nothing restarts");
                return Err(EnsureError::SignInHeld(Held::Late));
            };
            match asked {
                Ok(place) => {
                    if pinned.is_some() {
                        wanted = crate::cli::folder::sign_in_folder(&place.home);
                        on_account = wanted.as_ref().map(|_| place.account.clone());
                    }
                    // The worker's own folder, or the account's when it is
                    // the same one.
                    let own = match &wanted {
                        None => !self.own_folder_is_slot(),
                        Some(dir) => self.is_own_folder(dir),
                    };
                    if own {
                        tracing::info!(session = %id, turn = %restart.turn_id, "Claude Code would restart in the folder harness.config_dir names, whose sign-in it refused: nothing restarts");
                        return Err(EnsureError::SignInEnded(
                            crate::cli::accounts::Failure::Api {
                                message: crate::cli::accounts::own_folder_refused(
                                    &self.config.config_dir,
                                ),
                            },
                        ));
                    }
                    // A pinned account whose sign-in is elsewhere than the
                    // turn's end found it (made global, or no longer global,
                    // since): nothing of the session changes, and the turn
                    // holds; the next message resolves the account anew.
                    if pinned.is_some() && wanted != restart.home {
                        tracing::info!(session = %id, turn = %restart.turn_id, ended_in = ?restart.home, now_in = ?wanted, "the pinned account changed place during the restart on its sign-in: nothing restarts");
                        return Err(EnsureError::SignInHeld(Held::Relocated));
                    }
                    pinned_place = pinned;
                    if place.label != restart.label {
                        tracing::info!(session = %id, turn = %restart.turn_id, was = %restart.label, now = %place.label, "the Claude Code account changed before Claude Code restarted on its sign-in");
                    }
                    self.with(id, |s| {
                        if let Some(turn) = s.turn.as_mut().filter(|t| t.id == restart.turn_id) {
                            turn.sign_in_label = Some(place.label.clone());
                        }
                    });
                    sign_in_label = Some(place.label);
                }
                Err(end) => {
                    tracing::info!(session = %id, turn = %restart.turn_id, "the Claude Code account has no sign-in to restart on any more");
                    return Err(EnsureError::SignInEnded(end.into_failure()));
                }
            }
        }
        // A session started before the skip setting: what its transcript
        // says, read once (`skip.rs`).
        self.settle_skip_seen(id).await;
        // Something said in the session `/bg` moved it to: that one goes on.
        self.follow_move(id);
        let Some((bg_id, claude, started, launch, cwd, folder, delegated)) = self.with(id, |s| {
            (
                s.bg.clone(),
                s.claude_session_id.clone(),
                s.started,
                s.launch.clone(),
                s.cwd.clone(),
                s.config_dir.clone(),
                s.delegated,
            )
        }) else {
            return Err(EnsureError::Failed("conversation gone".into()));
        };
        // A session that began outside the Chat, started by the worker for the
        // first time (`adopt.rs`).
        let adopted = self.with(id, |s| s.outside) == Some(true);
        let limited = self.with(id, |s| s.limited) == Some(true);
        // Neither runs without permission questions, whatever the turn says.
        let asks = delegated || limited;
        let config = self.config.on(folder.as_deref());
        let hooks = self.hooks_on.load(std::sync::atomic::Ordering::SeqCst);
        if limited && let Some(why) = self.limits_unheld().await {
            return Err(EnsureError::Failed(why.into()));
        }
        let stream = self.stream_on.load(std::sync::atomic::Ordering::SeqCst);
        // Whether the daemon still lists the session, running or ended, as
        // the lookup below read it (None: not asked, or a row that may be
        // about it it could not read).
        let mut listed: Option<bool> = None;
        let running = match (&bg_id, self.pane(id)) {
            (Some(bg_id), Some(pane)) if &pane.id == bg_id && pane.alive() => true,
            (Some(bg_id), _) => match restart {
                // A restart on its sign-in asks within its wait: a daemon
                // that does not answer by then holds it. A Stop meanwhile
                // ends the turn at once.
                Some(restart) => {
                    let (found, ended) = self
                        .watching_stop(
                            id,
                            asking.as_deref(),
                            bg::find_known_within(&config, bg_id, restart.left()),
                        )
                        .await;
                    if ended {
                        return Err(EnsureError::Stopped);
                    }
                    match found {
                        Ok((row, known)) => {
                            listed = known;
                            row.is_some()
                        }
                        Err(error) => {
                            tracing::info!(session = %id, turn = %restart.turn_id, %error, "Claude Code's daemon could not say in time whether the session runs: nothing restarts");
                            return Err(EnsureError::SignInHeld(Held::Unseen));
                        }
                    }
                }
                // A Stop while the daemon is asked ends the turn at once,
                // whatever it answers.
                None => {
                    let (found, ended) = self
                        .watching_stop(id, asking.as_deref(), bg::find_known(&config, bg_id))
                        .await;
                    if ended {
                        return Err(EnsureError::Stopped);
                    }
                    let (row, known) = found.map_err(|e| EnsureError::Failed(e.to_string()))?;
                    listed = known;
                    row.is_some()
                }
            },
            _ => false,
        };
        let moving = folder != wanted;
        // The daemon of the folder it starts in keeps its saved options. A
        // move has the new folder's daemon forget the session, so it starts
        // there with every flag.
        let fits_folder = !moving && launch.as_ref().is_some_and(|l| l.config_dir == wanted);
        // A launch whose daemon forgot the session since fits none
        // (`Launch::forget`): it starts with every flag.
        let fits_flags = launch.as_ref().is_some_and(|l| {
            l.version == LAUNCH_VERSION
                && want
                    .model
                    .as_ref()
                    .is_none_or(|m| Some(m) == l.model.as_ref())
                && want
                    .effort
                    .as_ref()
                    .is_none_or(|e| Some(e) == l.effort.as_ref())
        });
        let fits_setup = launch
            .as_ref()
            .is_some_and(|l| l.hooks == hooks && l.stream == stream);
        // With or without `--dangerously-skip-permissions`, as the turn asks
        // (a session started before the setting: as its transcript said).
        let claude_args = &self.config.claude_args;
        let fits_skip =
            crate::cli::skip::fits(want.skip_permissions, launch.as_ref(), asks, claude_args);
        // A removed rule set a permission mode: Claude Code would resume in
        // it, so the daemon forgets the session and it starts again in the
        // mode the remaining rules give (`Launch::mode_reset`).
        let fits_mode = launch.as_ref().is_none_or(|l| !l.mode_reset);
        // Started before the conversation had limits (`limited.rs`).
        let fits_limits = !limited || launch.as_ref().is_some_and(|l| l.limited);
        // What Claude Code takes only when it starts, the session kept.
        let fits_start = fits_skip && fits_mode && fits_limits;
        // A turn that failed on Claude Code's sign-in runs again on a Claude
        // Code that read the sign-in anew (`accounts.rs`): a process whose
        // folder's sign-in changed under it keeps the one it read at start.
        // A size somebody chose. Its settings file is read anew at any start,
        // so it needs none of the flags again.
        let fits_window = crate::cli::window::fits(want.auto_compact, launch.as_ref());
        let fits = fits_flags && fits_setup && fits_folder && fits_start && fits_window && !sign_in;
        // The person asked for it in the Chat (never for an agent's
        // sub-agent). A start this builds with flags takes the bypass flag
        // only from what is configured now, this and `harness.claude_args`,
        // never from an earlier start's record or a transcript; a resume
        // with no flag, while the daemon still holds the session, keeps the
        // options the daemon saved (`plain_resume` below), as in 0.9.1. This
        // is also the only consent the worker acts on for the person (Claude
        // Code's warning accepted, the refusal told as theirs). A turn that
        // does not say (an older harness) asks nothing.
        let skipping = want.skip_permissions == Some(true) && !asks;
        // What the turn wants of the flag, for what shows before the prompt.
        let expect = crate::cli::skip::Expect {
            asked: skipping,
            flag: skipping || (!asks && crate::cli::skip::in_args(claude_args)),
        };
        // Restarting (for another folder, model, effort, setup or skip
        // setting) stops the session: never while Claude Code is busy in it,
        // nor while a sub-agent of it runs (a restart would cut its work). A
        // session held by Claude Code's account question never started
        // anything: it moves (`owner.rs`). Its background shells and
        // monitors may run for ever: they end with it.
        let mut ran_in = None;
        // A restart on its sign-in held for want of a row that says what
        // Claude Code does (no answer, not listed, or no look in time), not
        // for one at work.
        let mut unseen = true;
        // Listed idle, but its terminal showed nothing the last look could
        // read.
        let mut unread = false;
        // What holds the restart, for the words of a move that waits.
        let mut holds = crate::cli::in_use::Holds::Unknown;
        // A Stop while a restart on its sign-in looks (its daemon asked, its
        // terminal read) ends the turn at once.
        let (busy, ended) = self
            .watching_stop(id, restart.and(asking.as_deref()), async {
        match &bg_id {
            Some(bg_id) if running && !fits => loop {
                // A restart on its sign-in decides within its wait: past it,
                // nothing restarts.
                if restart.is_some_and(|r| r.left().is_zero()) {
                    break true;
                }
                let look = self
                    .restart_look_within(&config, bg_id, restart.map(SignInRestart::left))
                    .await;
                // An answer that came past the wait says nothing: the hold
                // tells what the looks within it read.
                if restart.is_some_and(|r| r.left().is_zero()) {
                    break true;
                }
                ran_in = look.cwd.clone().or(ran_in.take());
                let subagents = self.running_subagents(id);
                if subagents > 0 {
                    tracing::info!(session = %id, subagents, "sub-agents of the session still run");
                }
                // A turn that failed on the sign-in restarts a Claude Code
                // its daemon lists now (a row, not none) idle (as Claude
                // Code 2.1.348 lists one that refused its sign-in), its
                // terminal showing no choice of the person's, or
                // waiting only on its sign-in, as its terminal shows it
                // (`pane::sign_in_wait`): never on a permission prompt (as
                // its row or its terminal says), nor on anything else a
                // person decides. Busy otherwise, or not listed in a row
                // that can be read: it waits as any restart does.
                // An answer says what the last one did; none leaves it.
                // A new answer replaces what the last look read; a listing
                // that timed out says nothing new.
                if look.answered {
                    unseen = !look.listed;
                    unread = false;
                }
                let quiet = match sign_in {
                    false => !look.busy,
                    true => {
                        look.listed
                            && match look.busy {
                                // Idle by its row, and its terminal shows it
                                // at its prompt with no choice of the
                                // person's either: one that shows nothing
                                // yet, or cannot be read, is looked at again.
                                false => match self
                                    .quiet_for_restart(
                                        id,
                                        bg_id,
                                        restart
                                            .map(SignInRestart::left)
                                            .unwrap_or_default()
                                            .min(Duration::from_millis(RESTART_DRAW_MS)),
                                    )
                                    .await
                                {
                                    Some(quiet) => quiet,
                                    None => {
                                        tracing::debug!(session = %id, "Claude Code's terminal shows nothing yet: the restart looks again");
                                        unread = true;
                                        false
                                    }
                                },
                                true => {
                                    look.only_waits
                                        && !look.on_permission
                                        && self.waits_on_sign_in(id, bg_id).await
                                }
                            }
                    }
                };
                // Counted again: one may have started while the terminal was
                // read (a client attached anew draws a moment later).
                let subagents = self.running_subagents(id);
                if subagents == 0 && quiet {
                    // What a look read past the wait decides nothing.
                    if restart.is_some_and(|r| r.left().is_zero()) {
                        break true;
                    }
                    if sign_in && look.busy {
                        tracing::info!(session = %id, "Claude Code only waits on its sign-in's dialog after its sign-in error: it restarts");
                    }
                    break false;
                }
                // A restart on the sign-in looks again while its wait
                // lasts: a Claude Code still ending the refused turn, or a
                // daemon slow to answer, is not one at work yet. Past it,
                // it is held.
                if let Some(restart) = restart {
                    if !restart.left().is_zero() && self.turn_runs(id, &restart.turn_id) {
                        tokio::time::sleep(restart.left().min(Duration::from_millis(300))).await;
                        continue;
                    }
                    break true;
                }
                holds = if subagents > 0 {
                    crate::cli::in_use::Holds::SubAgents(subagents)
                } else if look.only_waits {
                    crate::cli::in_use::Holds::Asking
                } else if look.listed {
                    crate::cli::in_use::Holds::Answer
                } else {
                    crate::cli::in_use::Holds::Unknown
                };
                break subagents > 0
                    || (look.busy && !self.held_by_account_question(id, bg_id).await);
            },
            _ => false,
        }
            })
            .await;
        if ended {
            return Err(EnsureError::Stopped);
        }
        let step = start_step(running, fits, busy);
        // A restart on its sign-in is the turn's that asked for it: stopped
        // or replaced since, or ended by a limit or an account failure the
        // proxy saw meanwhile, nothing of the session changes.
        if let Some(restart) = restart {
            self.restart_still_wanted(id, restart)?;
        }
        // A run again after a sign-in error never types into the process
        // that refused the sign-in.
        if step == Start::Keep && sign_in {
            let held = if unseen {
                Held::Unseen
            } else if unread {
                Held::Unread
            } else {
                Held::AtWork
            };
            tracing::info!(session = %id, ?held, "Claude Code is not seen idle: the turn that failed on its sign-in does not run again on it");
            return Err(EnsureError::SignInHeld(held));
        }
        if step == Start::Keep && !fits_limits {
            tracing::info!(session = %id, "Claude Code is busy with work from before the conversation had limits: the message does not go to it");
            return Err(EnsureError::Failed(
                crate::cli::limited::BEGAN_BEFORE.into(),
            ));
        }
        if step == Start::Keep && adopted {
            tracing::info!(session = %id, "Claude Code is at work in a session that began outside the Chat: the message does not go to it");
            return Err(EnsureError::Failed(crate::cli::adopt::AT_WORK.into()));
        }
        if step == Start::Keep {
            tracing::info!(
                session = %id, folder_changes = moving, flags_change = !fits_flags, setup_changes = !fits_setup,
                skip_changes = !fits_skip, mode_resets = !fits_mode, window_changes = !fits_window, sign_in,
                "Claude Code is busy: the message goes to the running session, and the restart waits for a turn that finds it idle"
            );
            // Said once in the Chat, until the restart happens; a move to
            // another account says where it goes and what holds it (D391).
            self.tell_held(id, moving, wanted.as_deref(), on_account.as_deref(), holds)
                .await;
        } else if fits {
            // Nothing waits any more (the setting went back, say).
            self.with(id, |s| s.restart_held_told = false);
            self.tell_move_dropped(id).await;
        }
        if matches!(step, Start::Attach | Start::Keep) {
            if let Some(bg_id) = &bg_id {
                let pane = self.attach(id, bg_id).await.map_err(EnsureError::Failed)?;
                // Seen running with no account in use known (a conversation
                // from before D390): written now.
                if self.with(id, |s| s.in_use.account.is_none()) == Some(true) {
                    let (me, id) = (self.clone(), id.to_string());
                    tokio::spawn(async move { me.seen_running(&id).await });
                }
                // A launch that gave up waiting for the prompt left its pane
                // (and a client attached anew draws nothing yet): what shows
                // may be a dialog, which the message would answer.
                self.wait_ready(id, &pane, expect, asking.as_deref())
                    .await?;
            }
            return Ok(false);
        }
        // Stopped (or replaced) meanwhile: nothing of the session changes,
        // and nothing starts.
        if restart.is_none() {
            self.launch_still_wanted(id, owner, asking.as_deref())?;
        }
        // An agent's sub-agent starts only in the folder the harness
        // checked, before anything of the running session stops.
        if delegated && let Some(why) = crate::cli::delegated::folder_refusal(Path::new(&cwd)) {
            return Err(EnsureError::Failed(why));
        }
        if skipping {
            // Where Claude Code would not run without questions, the turn
            // fails before anything of the running session stops.
            let target = self.config.on(wanted.as_deref());
            if let Some(why) = crate::cli::skip::refusal(&target, Path::new(&cwd)) {
                return Err(EnsureError::Refused(why));
            }
            // Its one-time warning, accepted for the person, who consented
            // in the Chat: `claude --bg` refuses the flag until it is (D7).
            match crate::cli::skip::accept_warning(&target.config_dir) {
                Ok(true) => tracing::info!(
                    session = %id, folder = %target.config_dir.display(),
                    "recorded the acceptance of Claude Code's Bypass Permissions warning in the folder's settings.json, as Claude Code does"
                ),
                Ok(false) => {}
                Err(error) => tracing::warn!(
                    session = %id, %error,
                    "the acceptance of Claude Code's Bypass Permissions warning could not be recorded; Claude Code may refuse the flag"
                ),
            }
        }
        let model = want
            .model
            .clone()
            .or_else(|| launch.as_ref().and_then(|l| l.model.clone()));
        let effort = want
            .effort
            .clone()
            .or_else(|| launch.as_ref().and_then(|l| l.effort.clone()));
        // What ends with the restart, for its notice (D392): the background
        // shells and monitors, and the account it ran on.
        let (ended_commands, was_in_use) = self
            .with(id, |s| {
                (s.background.live_labels(), s.in_use.account.clone())
            })
            .unwrap_or_default();
        if running && let Some(bg_id) = &bg_id {
            if !ended_commands.is_empty() {
                tracing::info!(session = %id, count = ended_commands.len(), "the restart ends the session's background shells and monitors");
            }
            self.set_pane(id, None);
            // A Stop while Claude Code stops ends the turn cancelled at
            // once; the stop runs to its end, and a session it stopped is
            // left stopped, which the next turn starts again as any. A
            // restart on its sign-in gives `claude stop` what is left of its
            // wait (not its 30 seconds, under the launch's lock): given up
            // then, the session may stop later or not, as one that could
            // not be stopped.
            let stopping = async {
                match restart {
                    Some(restart) => tokio::time::timeout(restart.left(), bg::stop(&config, bg_id))
                        .await
                        .ok(),
                    None => Some(bg::stop(&config, bg_id).await),
                }
            };
            let (stopped, ended) = self.watching_stop(id, asking.as_deref(), stopping).await;
            if ended {
                return Err(EnsureError::Stopped);
            }
            let Some(stopped) = stopped else {
                tracing::warn!(session = %id, "stopping the background session to restart it on its sign-in did not end within the wait: given up, the turn does not run again on it");
                return Err(EnsureError::SignInHeld(Held::Unstopped));
            };
            if let Err(error) = stopped {
                // It may still run: started again (or elsewhere), the
                // conversation would go on twice. The message goes to it as
                // it is, and the restart waits for a later idle turn.
                // A restart on its sign-in asks within what is left of its
                // wait (under the launch lock, which the next turn waits
                // for): gone by then, it goes on; listed, or no answer, it
                // holds.
                if let Some(restart) = restart {
                    let (listed, ended) = self
                        .watching_stop(
                            id,
                            asking.as_deref(),
                            crate::cli::folder::listed_within(&config, bg_id, restart.left()),
                        )
                        .await;
                    if ended {
                        return Err(EnsureError::Stopped);
                    }
                    match listed {
                        // Gone: said below.
                        Some(false) => {}
                        listed => {
                            tracing::warn!(session = %id, %error, ?listed, "stopping the background session to restart it on its sign-in failed: the turn does not run again on it");
                            return Err(EnsureError::SignInHeld(Held::Unstopped));
                        }
                    }
                } else if let Err(still) = self.ended_in(&config, bg_id).await {
                    tracing::warn!(
                        session = %id, %error, %still,
                        "stopping the background session to restart it failed: the message goes to the running session, and the restart waits for a later turn that finds it idle"
                    );
                    if !fits_limits {
                        return Err(EnsureError::Failed(
                            crate::cli::limited::BEGAN_BEFORE.into(),
                        ));
                    }
                    if adopted {
                        return Err(EnsureError::Failed(crate::cli::adopt::AT_WORK.into()));
                    }
                    let pane = self.attach(id, bg_id).await.map_err(EnsureError::Failed)?;
                    self.wait_ready(id, &pane, expect, asking.as_deref())
                        .await?;
                    return Ok(false);
                }
                tracing::warn!(session = %id, %error, "stopping the background session failed, but it ended");
            }
        }
        // What was on its way to the previous session (stopped above, or
        // exited) never reaches the next one.
        self.give_up_steers(id, "Claude Code starts again").await;
        // Nor do its calls end, and no answer given there is for a new one.
        self.with(id, |s| {
            s.open_calls.clear();
            s.given.clear();
        });
        // A Stop (or a limit) while the session stopped: nothing starts.
        // The session is left as one that ended, which the next turn
        // starts again as any.
        if let Some(restart) = restart {
            self.restart_still_wanted(id, restart)?;
        }
        if moving {
            // A restart on its sign-in has the old folder's daemon say that
            // the session ended within what is left of its wait (under the
            // launch's lock): listed, or no answer by then, it holds with
            // nothing moved. Any other move asks as it always does.
            let confirmed = match (restart, &bg_id) {
                (Some(restart), Some(bg_id)) => {
                    let (listed, ended) = self
                        .watching_stop(
                            id,
                            asking.as_deref(),
                            crate::cli::folder::listed_within(&config, bg_id, restart.left()),
                        )
                        .await;
                    if ended {
                        return Err(EnsureError::Stopped);
                    }
                    match listed {
                        Some(false) => true,
                        Some(true) => return Err(EnsureError::SignInHeld(Held::Unstopped)),
                        None => return Err(EnsureError::SignInHeld(Held::Unseen)),
                    }
                }
                _ => false,
            };
            // Right before the conversation moves, after that wait: a
            // pinned account's sign-in is still in the folder it moves to
            // (made global, or no longer global, meanwhile: it holds with
            // nothing moved), and then, last, the turn still wants it (not
            // replaced, no limit the proxy saw, during either wait).
            if let Some(restart) = restart {
                if let Some(account) = &pinned_place {
                    self.place_still_holds(
                        id,
                        restart,
                        account,
                        wanted.as_deref(),
                        asking.as_deref(),
                    )
                    .await?;
                }
                self.restart_still_wanted(id, restart)?;
            }
            // Run to its end (never cut mid-copy); a Stop meanwhile ends
            // the turn at once, and nothing starts after.
            let (moved, ended) = self
                .watching_stop(id, asking.as_deref(), async {
                    if confirmed {
                        self.move_ended(id, &config, wanted.as_deref(), ran_in.as_deref())
                            .await
                    } else {
                        self.move_folder(id, &config, wanted.as_deref(), ran_in.as_deref())
                            .await
                    }
                })
                .await;
            if ended {
                return Err(EnsureError::Stopped);
            }
            moved.map_err(EnsureError::Failed)?;
        }
        let target = self.config.on(wanted.as_deref());
        let has_transcript = started && claude.is_some() && self.jsonl_path(id).is_some();
        let cwd_path = Path::new(&cwd);
        let mut flags = self.launch_flags(
            id,
            &target,
            cwd_path,
            model.as_deref(),
            effort.as_deref(),
            skipping,
        );
        // The mode the remaining rules give, after a removed mode rule, or in
        // place of the one a session that began in a terminal was left in:
        // never beside a mode the flags name already, nor beside the skip
        // flag (Claude Code then runs in bypass whatever the mode says).
        if (!fits_mode || adopted)
            && !crate::cli::skip::in_flags(&flags)
            && !flags
                .iter()
                .any(|f| f == "--permission-mode" || f.starts_with("--permission-mode="))
            && let Some(mode) = self.restart_mode(id)
        {
            flags.extend(["--permission-mode".to_string(), mode]);
        }
        // With no flag only while a daemon holds what its start recorded:
        // one forgot it since, and the start that was to follow did not
        // happen (stopped, or held), every flag again (`fits_flags`); so too
        // when the lookup above found it listed nowhere in its daemon (the
        // person ran `claude rm`, or the daemon lost it). A row about it the
        // lookup could not read says nothing: as before.
        let held_by_daemon = listed != Some(false);
        if listed == Some(false) {
            tracing::info!(session = %id, "the daemon no longer lists the background session: Claude Code starts with every flag");
        }
        let mut resume_as_it_was = fits_flags && fits_folder && fits_start && held_by_daemon;
        // One started before each conversation had its own settings file
        // would start again on the shared one, which can't say which
        // conversation it is: its daemon forgets it, and the same session
        // starts with every flag. One that must not be forgotten goes on as
        // it was: a copy, for this alone, would cost more than it gives. So
        // does a restart on its sign-in, which has only so long to start.
        let own_settings = launch.as_ref().is_some_and(|l| l.own_settings);
        if resume_as_it_was
            && restart.is_none()
            && has_transcript
            && !own_settings
            && let Some(bg_id) = &bg_id
            && self.ended_in(&config, bg_id).await.is_ok()
            && self.forget_bg(id, &config, bg_id, ran_in.as_deref()).await
        {
            resume_as_it_was = false;
        }
        let plain_resume = has_transcript && resume_as_it_was;
        let own_settings = own_settings || !plain_resume;
        // Whether the session that starts skips permission questions: as it
        // did, resumed with its saved options (what its start recorded, else
        // nothing recorded now either), else as its flags say.
        let (skip_now, skip_recorded, skip_seen) = if plain_resume {
            (
                crate::cli::skip::runs_skipping(launch.as_ref(), delegated),
                launch.as_ref().and_then(|l| l.skip_permissions),
                launch.as_ref().and_then(|l| l.skip_seen),
            )
        } else {
            let on = crate::cli::skip::in_flags(&flags);
            (on, Some(on), None)
        };
        // The deadline of its held messages (`inbox.rs`). It reads its
        // settings file anew at each start; the one all shared before says
        // none.
        let waits_ms = own_settings
            .then(|| crate::cli::inbox::given_ms(crate::cli::inbox::own_deadline(&target)))
            .flatten();
        let mut defaults = String::new();
        if own_settings {
            let asked = self.call_defaults(id, &target, cwd_path);
            let (given, ended) = self.watching_stop(id, asking.as_deref(), asked).await;
            if ended {
                return Err(EnsureError::Stopped);
            }
            defaults = given;
        }
        // Claude Code takes `--dangerously-skip-permissions`,
        // `--permission-mode` and the gate of a conversation with limits
        // only at its start, and its daemon resumes a
        // session it knows with its saved options (flags start a copy): the
        // daemon forgets it first, and the same session then continues with
        // the new flags, under the same id, as after a move. One `claude rm`
        // must not forget (it may still run, or has a worktree of its own)
        // is copied, a new id. So too for a background session the person
        // started, which the worker starts for the first time.
        if ((!fits_start && fits_folder) || (adopted && !moving))
            && has_transcript
            && let Some(bg_id) = &bg_id
        {
            self.forget_session(id, &config, bg_id, ran_in.as_deref())
                .await;
        }
        // The last word, right before Claude Code starts, after every wait
        // above: the turn still wants it (not stopped, nor replaced, nor
        // ended by a limit the proxy saw); a restart on its sign-in with no
        // session to stop starts only within its wait; and a pinned
        // account's sign-in is still in the folder Claude Code starts in
        // (asked again, once: the move and the forgetting above took a
        // while).
        match restart {
            Some(restart) => {
                if let Some(account) = &pinned_place {
                    self.place_still_holds(
                        id,
                        restart,
                        account,
                        wanted.as_deref(),
                        asking.as_deref(),
                    )
                    .await?;
                }
                self.restart_still_wanted(id, restart)?;
                if !running && restart.left().is_zero() {
                    tracing::info!(session = %id, turn = %restart.turn_id, "Claude Code would start again after the wait that follows its sign-in error: nothing starts");
                    return Err(EnsureError::SignInHeld(Held::Late));
                }
            }
            None => self.launch_still_wanted(id, owner, asking.as_deref())?,
        }
        let auto_compact = own_settings
            .then(|| {
                want.auto_compact
                    .or(launch.as_ref().and_then(|l| l.auto_compact))
            })
            .flatten();
        if own_settings
            && let Err(error) =
                self.write_conversation_settings(id, waits_ms, &defaults, auto_compact)
        {
            return Err(EnsureError::Failed(format!(
                "the harness could not write the conversation's Claude Code settings ({error:#})"
            )));
        }
        // Open in a terminal of the person's: Claude Code starts a copy.
        let in_terminal = claude.as_deref().is_some_and(|claude| {
            crate::cli::adopt::open_in_terminal(&config.config_dir, claude).is_some()
        });
        // Sub-agents last written before this start ran in the process that
        // is gone (stopped above, or ended by itself).
        let launched_at = std::time::SystemTime::now();
        let result = match (&claude, has_transcript) {
            // The same session again (it reads its settings file anew).
            (Some(uuid), true) if resume_as_it_was => {
                bg::start(&target, cwd_path, Some(uuid), &[]).await
            }
            // A copy with the new model or effort; in a folder whose daemon
            // never ran it (or forgot it), the same session with every flag
            // again.
            (Some(uuid), true) => bg::start(&target, cwd_path, Some(uuid), &flags).await,
            _ => bg::start(&target, cwd_path, None, &flags).await,
        };
        let (new_bg, new_claude) = match result {
            Ok(Started::Ok { id: b, session_id }) => (b, session_id),
            Ok(Started::NotTrusted(said)) => return Err(EnsureError::NotTrusted(said)),
            Err(error) => {
                self.keep_unnamed(id, delegated, &target, &error);
                // Claude Code refused the flag (its warning not accepted,
                // root): told by who wanted it.
                let printed = format!("{error:#}");
                if skip_now && crate::cli::skip::refused_text(&printed) {
                    return Err(crate::cli::skip::refusal_error(
                        &printed,
                        skipping,
                        claude_args,
                    ));
                }
                return Err(EnsureError::Failed(error.to_string()));
            }
        };
        if let Some(old) = bg_id.as_ref().filter(|old| **old != new_bg && !moving) {
            // The old session ended above; its conversation stays on disk.
            // (A move had the old folder forget it already.)
            self.forget_bg(id, &config, old, ran_in.as_deref()).await;
        }
        let copy = claude.as_ref().is_some_and(|c| *c != new_claude);
        let kept = self.with(id, |s| {
            // Handed over by `/bg` since this start looked at the session.
            let alone = s.bg.take().filter(|bg| Some(bg) != bg_id.as_ref());
            s.moved_to = None;
            s.outside = false;
            s.bg = Some(new_bg.clone());
            s.claude_session_id = Some(new_claude.clone());
            s.started = true;
            if !has_transcript {
                s.earlier = Some(Default::default());
            }
            s.launch = Some(Launch {
                version: LAUNCH_VERSION,
                hooks,
                stream,
                model: model.clone(),
                effort: effort.clone(),
                config_dir: wanted.clone(),
                skip_permissions: skip_recorded,
                skip_seen,
                mode_reset: false,
                waits_ms,
                own_settings,
                limited,
                auto_compact,
                engine_url: own_settings
                    .then(|| self.config.engine_url.clone())
                    .flatten(),
            });
            s.restart_held_told = false;
            s.move_held_told = None;
            if copy {
                s.read_from_the_start();
            }
            alone
        });
        if copy {
            self.left_for_a_copy(claude.clone());
        }
        if kept.is_none() {
            // The conversation was deleted while Claude Code started: `forget`
            // had no session to stop, so this one ends here.
            let session = Left {
                folder: target.config_dir.clone(),
                bg: new_bg.clone(),
            };
            self.world().leave(id, delegated, vec![session.clone()]);
            self.save_state();
            match bg::stop(&target, &new_bg).await {
                Ok(()) => match bg::rm_safely(&target, &new_bg, &cwd, None, None).await {
                    Ok(bg::Forgot::Removed) => self.no_longer_left(id, &[session]),
                    Ok(bg::Forgot::NotListed) => {
                        tracing::warn!(bg = %new_bg, "a deleted conversation's background session is not listed as ended: it is left as it is")
                    }
                    Ok(bg::Forgot::Kept(why)) => {
                        tracing::warn!(bg = %new_bg, %why, "a deleted conversation's background session is left in the daemon's list")
                    }
                    Err(error) => {
                        tracing::debug!(%error, "removing a deleted conversation's background session failed")
                    }
                },
                Err(error) => {
                    tracing::warn!(%error, bg = %new_bg, "stopping a deleted conversation's background session failed")
                }
            }
            return Err(EnsureError::Failed("conversation gone".into()));
        }
        self.save_state();
        // The conversation's metadata names the account it runs on now (D390).
        self.now_runs_on(id, wanted.as_deref(), on_account.as_deref())
            .await;
        {
            let (me, id) = (self.clone(), id.to_string());
            tokio::spawn(async move {
                me.end_children_stopped_before(&id, launched_at, "Claude Code started again")
                    .await
            });
        }
        let how = format!(
            "{}{}{}",
            model
                .as_deref()
                .map(crate::cli::catalog::model_name)
                .unwrap_or_else(|| "default model".into()),
            effort
                .as_deref()
                .map(|e| format!(", {e} effort"))
                .unwrap_or_default(),
            if skip_now {
                ", without permission prompts"
            } else {
                ""
            }
        );
        tracing::info!(
            session = %id, bg = %new_bg, claude = %new_claude, %cwd, %how, skip = skip_now, sign_in,
            config_dir = %target.config_dir.display(),
            "{}", if claude.is_none() { "started claude in the background" } else if copy { "restarted claude as a copy" } else { "continued claude" }
        );
        let attach = attach_command(target.config_dir_env.as_deref(), &new_bg);
        // What a "Switch now" stopped first, else what this restart ended.
        let ended = self
            .with(id, |s| s.switch_ended.take())
            .flatten()
            .unwrap_or_else(|| crate::cli::in_use::Ended {
                commands: if running { ended_commands } else { Vec::new() },
                ..Default::default()
            });
        // A move to another account says so, and what ended with it (D391).
        let moved_to = match (&claude, moving) {
            (Some(_), true) => self.moved_label(id, was_in_use.as_deref()).await,
            _ => None,
        };
        let line = if in_terminal && (copy || moving) {
            format!(
                "This session is still open in a terminal, so Claude Code goes on here in a copy of it ({how}); what happens in that terminal no longer shows here. To open this one in a terminal: {attach}"
            )
        } else if claude.is_none() || (adopted && !running) {
            format!(
                "Claude Code is running in the background ({how}). To open the same terminal: {attach}"
            )
        } else if let Some(to) = moved_to {
            format!(
                "{} To open the same terminal: {attach}",
                crate::cli::in_use::moved(&to, &ended)
            )
        } else {
            let ended = crate::cli::in_use::ended_words(&ended)
                .map(|what| format!(" Ended with the restart: {what}."))
                .unwrap_or_default();
            format!(
                "Restarted Claude Code ({how}); the conversation goes on.{ended} To open the same terminal: {attach}"
            )
        };
        // A restart for a sign-in says so in words of its own, naming the
        // account it restarted on, what ended with it, and, for a turn
        // Claude Code started by itself, that it was asked to go on (D396).
        match &sign_in_label {
            Some(label) => {
                let wake = restart.is_some_and(|r| {
                    self.with(id, |s| {
                        s.turn.as_ref().is_some_and(|t| t.id == r.turn_id && t.wake)
                    }) == Some(true)
                });
                let ended = crate::cli::in_use::ended_words(&ended)
                    .map(|what| format!(" Ended with the restart: {what}."))
                    .unwrap_or_default();
                let words = if wake {
                    crate::cli::accounts::going_on_again(label, moving)
                } else {
                    crate::cli::accounts::running_again(label, moving)
                };
                self.notice(id, &format!("{words}{ended}")).await
            }
            None => self.notice(id, &line).await,
        }
        if let Some(Some(alone)) = kept {
            self.goes_on_alone(id, &alone).await;
        }
        let pane = self
            .attach(id, &new_bg)
            .await
            .map_err(EnsureError::Failed)?;
        let expect = crate::cli::skip::Expect {
            asked: skipping,
            flag: skip_now,
        };
        self.wait_ready(id, &pane, expect, asking.as_deref())
            .await?;
        Ok(true)
    }

    /// Has the daemon of `config`'s folder forget the background session
    /// `bg` of the conversation `id` once it ended (stopped just before, or
    /// ended by itself), so the next `--bg --resume` with flags continues it
    /// under the same id instead of starting a copy. Still running, a daemon
    /// that cannot say, or a session `claude rm` must not forget
    /// (`bg::rm_safely`): it is left as it is, and the resume starts a copy
    /// (a new id), as for another model.
    async fn forget_session(
        self: &Arc<Self>,
        id: &str,
        config: &crate::cli::config::Config,
        bg: &str,
        ran_in: Option<&str>,
    ) {
        if let Err(error) = self.ended_in(config, bg).await {
            tracing::warn!(%error, bg, "the background session still runs; Claude Code starts a copy of it");
            return;
        }
        if !self.forget_bg(id, config, bg, ran_in).await {
            tracing::info!(session = %id, bg, "Claude Code continues the conversation as a copy, under a new id");
        }
    }

    // -----------------------------------------------------------------------
    // Turns

    /// What was said aloud ([`keep_said`]), for the hook of a prompt that is no
    /// notification: once.
    pub(crate) fn take_said(self: &Arc<Self>, id: &str, prompt: &str) -> Option<String> {
        if !crate::cli::background::notifications(prompt).is_empty() {
            return None;
        }
        let said = self.with(id, |s| s.said.take()).flatten()?;
        self.save_state();
        Some(said)
    }

    /// `<ns>::harness::turn`.
    pub async fn on_turn(self: &Arc<Self>, payload: Value) -> Value {
        let session_id = payload["session_id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let turn_id = payload["turn_id"].as_str().unwrap_or_default().to_string();
        if session_id.is_empty() || turn_id.is_empty() {
            return json!({ "accepted": false });
        }
        if self.with(&session_id, |s| s.parent.is_some()) == Some(true) {
            tracing::info!(turn = %turn_id, "turn refused: the conversation is a sub-agent's");
            return json!({ "accepted": false });
        }
        // An agent's sub-agent (`delegated.rs`), refused before anything of
        // the conversation changes.
        let marked = match self.delegated_turn(&session_id, &payload) {
            Ok(marked) => marked,
            Err(why) => {
                tracing::info!(turn = %turn_id, "turn refused: {why}");
                return json!({ "accepted": false });
            }
        };
        if (crate::cli::delegated::is_delegated_turn(&payload)
            || marked
            || self.with(&session_id, |s| s.delegated) == Some(true))
            && let Some(why) = crate::cli::delegated::typed_refusal(
                &crate::cli::delegated::message_words(&payload["message"]),
            )
        {
            tracing::info!(turn = %turn_id, "turn refused: {why}");
            return json!({ "accepted": false });
        }
        if let Some(why) = self.limited_refusal(&session_id, &payload) {
            tracing::info!(turn = %turn_id, "turn refused: {why}");
            return json!({ "accepted": false, "reason": why });
        }
        let created = {
            let mut w = self.world();
            if w.sessions.contains_key(&session_id) {
                false
            } else {
                let cwd = payload["cwd"]
                    .as_str()
                    .filter(|c| !c.is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        crate::cli::config::home_dir().map(|h| h.to_string_lossy().into_owned())
                    })
                    .unwrap_or_else(|| "/".into());
                w.sessions.insert(
                    session_id.clone(),
                    crate::cli::sess::Sess::new(&session_id, &cwd),
                );
                true
            }
        };
        // The account the harness resolved for this turn (none without tmux),
        // which the stream proxy signs the conversation's requests with.
        let account = crate::cli::accounts::SessAccount::from_turn(&payload);
        let moved = self
            .with(&session_id, |s| {
                s.failure = None;
                let moved = s.account != account;
                if moved {
                    tracing::info!(session = %session_id, from = ?s.account.as_ref().map(|a| &a.id), to = ?account.as_ref().map(|a| &a.id), "the conversation's Claude Code account changed");
                }
                s.account = account;
                moved
            })
            .unwrap_or(false);
        // A conversation this turn created is marked now.
        let delegated = marked
            || match self.delegated_turn(&session_id, &payload) {
                Ok(marked) => marked,
                Err(why) => {
                    tracing::info!(turn = %turn_id, "turn refused: {why}");
                    return json!({ "accepted": false });
                }
            };
        let limits = self.take_limits(&session_id, &payload);
        let said = self.with(&session_id, |s| keep_said(s, &payload)) == Some(true);
        if created || moved || delegated || limits || said {
            self.save_state();
        }
        let entry_id = payload["user_entry_id"].as_str().unwrap_or_default();
        // What a turn that types its message wants `claude` to run with.
        let provider = payload["provider"].as_str();
        let want = Want {
            model: if provider.is_none_or(|p| p == PROVIDER) {
                payload["model"]
                    .as_str()
                    .and_then(crate::cli::catalog::model_id)
            } else {
                None
            },
            effort: payload["thinking_level"]
                .as_str()
                .and_then(crate::cli::catalog::effort_for)
                .map(str::to_string),
            skip_permissions: crate::cli::skip::from_turn(&payload),
            auto_compact: crate::cli::window::AutoCompact::from_turn(&payload),
        };
        let plan = self.with(&session_id, |s| {
            // A card opened since the check above: the message would answer
            // it, and only the person answers a sub-agent's cards.
            if s.delegated && !s.asks.is_empty() {
                tracing::info!(turn = %turn_id, "turn refused: an agent's sub-agent waits on the person's answer to a card");
                return None;
            }
            // Its end is on its way to the harness, which would close it under
            // Claude Code's work. Refused, the message is known undelivered.
            if s.left_ended.as_deref() == Some(turn_id.as_str()) {
                tracing::info!(turn = %turn_id, "turn refused: handed over after it ended as one left behind");
                return None;
            }
            if let Some(old) = &s.turn {
                tracing::info!(old = %old.id, new = %turn_id, "turn replaced");
            }
            crate::cli::behind::next_turn(s);
            // Of a conversation with limits: only the person answers a card.
            let by_no_person = crate::cli::limited::by_no_person(&payload, s.limited);
            // One waiting to run again after a sign-in error never ended for
            // the harness: it is reported, and the new one goes on.
            let recovering = s.turn.take().filter(|t| t.recovering);
            let mut turn = Turn::new(&turn_id, now_ms());
            // Only the turn the harness started for a marker's own send
            // follows it: a Chat message it recorded before that send is
            // typed as usual, even when it reaches this worker after it.
            let marker = s
                .external
                .iter()
                .position(|k| marker_entry_id(k) == entry_id)
                .and_then(|at| s.external.remove(at));
            let plan = if let Some(key) = marker {
                // A prompt typed in the terminal, or output Claude Code started by itself: already running there.
                turn.prompt_seen = true;
                turn.wake = key.starts_with(WAKE_PREFIX);
                if turn.wake {
                    s.waking = false;
                } else {
                    crate::cli::earlier::begins_at(s, entry_id);
                }
                let ended = std::mem::take(&mut s.ended_without_turn);
                // Claude Code's sign-in error that came before a wake's
                // turn: only that turn takes it, and fails on it.
                if turn.wake && let Some(early) = s.early_failure.take() {
                    s.failure = Some(early);
                }
                Plan::Follow {
                    wake: turn.wake,
                    ended,
                }
            } else if !by_no_person
                && !s.asks.is_empty()
                && !crate::cli::cards::waits_behind(&s.asks, &payload["message"])
            {
                // Claude Code waits in a hook: this message answers its card.
                turn.prompt_seen = true;
                Plan::Answer
            } else if !by_no_person
                && let Some((question, choice)) =
                    crate::cli::message::answered_by(s, &payload["message"])
            {
                // It chooses on a held message's card.
                turn.prompt_seen = true;
                if let Some(held) = &mut s.held {
                    held.turn = Some(turn_id.clone());
                    held.own_turn = true;
                }
                Plan::Held(question, choice)
            } else if !s.asks.is_empty()
                || !s.behind.is_empty()
                || crate::cli::message::waits(s)
            {
                turn.prompt_seen = true;
                let entry = Some(entry_id).filter(|e| !e.is_empty()).map(str::to_string);
                Plan::Behind(crate::cli::behind::add(s, &payload, entry, want.clone()))
            } else {
                Plan::Run
            };
            if payload["retry"] == true {
                // Kept until it is typed.
                let put_aside = s.put_aside.as_deref().map(user_message);
                s.unsent = s.unsent.take().or(put_aside);
            } else {
                s.put_aside = None;
            }
            let (message, delivers) =
                turn_message(&payload, &plan, &mut s.unsent, s.typed_entry.as_deref());
            // What a Run types is the person's message unless it is a retry's
            // "continue", or the message Claude Code already got.
            turn.untyped = delivers;
            // The entry of that message, recorded once it is typed.
            let entry = Some(entry_id)
                .filter(|e| delivers && !e.is_empty())
                .map(str::to_string);
            // Kept on a turn that types its message as it starts (one way
            // to tell it from a card's answer): a run again after a sign-in
            // error starts Claude Code the same way.
            if matches!(plan, Plan::Run) {
                turn.want = Some(want.clone());
                turn.entry = entry.clone();
            }
            s.turn = Some(turn);
            Some((plan, message, entry, recovering))
        })
        .flatten();
        let (plan, message, entry) = match plan {
            Some((plan, message, entry, recovering)) => {
                if let Some(old) = recovering {
                    tracing::info!(session = %session_id, old = %old.id, new = %turn_id, "a new turn came while the old one waited to run again after a sign-in error: the old one ends");
                    let (me, sid) = (self.clone(), session_id.clone());
                    tokio::spawn(async move { me.end_replaced(&sid, old).await });
                }
                (Some(plan), message, entry)
            }
            None => (None, Value::Null, None),
        };
        match plan {
            Some(Plan::Follow { wake, ended }) => {
                tracing::info!(turn = %turn_id, "turn follows {}", if wake { "output that started by itself" } else { "a prompt typed in the terminal" });
                let failed = self
                    .with(&session_id, |s| {
                        matches!(&s.failure, Some(crate::cli::accounts::Failure::Api { message }) if crate::cli::accounts::sign_in_error(message).is_some())
                    })
                    .unwrap_or(false);
                if wake && failed {
                    self.end_failed_wake_soon(&session_id, &turn_id);
                }
                if ended {
                    // Claude Code finished before this turn started.
                    let (me, sid, tid) = (self.clone(), session_id.clone(), turn_id.clone());
                    tokio::spawn(async move {
                        sleep_ms(300).await;
                        // Not one that got a message of its own to type since
                        // (`behind.rs`).
                        if me.with(&sid, |s| {
                            s.behind.is_empty()
                                && s.turn.as_ref().is_some_and(|t| t.id == tid && !t.untyped)
                        }) == Some(true)
                        {
                            me.end_turn(&sid, "completed", json!({}), false).await;
                        }
                    });
                }
            }
            Some(Plan::Answer) => {
                tracing::info!(turn = %turn_id, "turn answers a question card");
                let (me, sid, message) = (self.clone(), session_id.clone(), message.clone());
                tokio::spawn(async move { me.answer_by_message(&sid, &message).await });
            }
            Some(Plan::Held(question, choice)) => {
                tracing::info!(turn = %turn_id, "turn answers a held message's card");
                let (me, sid) = (self.clone(), session_id.clone());
                tokio::spawn(
                    async move { me.answer_held_by_message(&sid, &question, choice).await },
                );
            }
            Some(Plan::Behind(card)) => {
                tracing::info!(turn = %turn_id, "the turn's message waits for Claude Code's question");
                self.save_state();
                if let Some(question) = card {
                    self.ask_below(&session_id, &question);
                }
                // Behind a card the person may answer with a message, which
                // starts once this turn is over.
                let asked = self.with(&session_id, |s| {
                    let mut asks = s.asks.iter();
                    asks.any(|(question, _)| !crate::cli::cards::is_terminal_card(question))
                });
                if asked == Some(true) {
                    let (me, sid, tid) = (self.clone(), session_id.clone(), turn_id.clone());
                    tokio::spawn(async move {
                        me.end_turn_of(&sid, Some(&tid), "completed", json!({}), true)
                            .await;
                    });
                }
            }
            Some(Plan::Run) => {
                let again = payload["retry"] != true && !entry_id.is_empty() && entry.is_none();
                tracing::info!(
                    turn = %turn_id, model = ?want.model, effort = ?want.effort,
                    skip_permissions = ?want.skip_permissions,
                    skip_source = ?crate::cli::skip::source(&payload),
                    retry = payload["retry"] == true, again, "turn"
                );
                let (me, sid, tid, message) = (
                    self.clone(),
                    session_id.clone(),
                    turn_id.clone(),
                    message.clone(),
                );
                tokio::spawn(
                    async move { me.run_turn(&sid, &tid, &message, entry, want, None).await },
                );
            }
            None => return json!({ "accepted": false }),
        }
        json!({ "accepted": true })
    }

    pub(crate) fn turn_is(&self, id: &str, turn_id: &str) -> bool {
        self.with(id, |s| s.turn.as_ref().is_some_and(|t| t.id == turn_id)) == Some(true)
    }

    /// Whether `turn_id` is the running turn, and the Chat stopped it.
    fn turn_stopping(&self, id: &str, turn_id: &str) -> bool {
        self.with(id, |s| {
            s.turn
                .as_ref()
                .is_some_and(|t| t.id == turn_id && t.stopping)
        }) == Some(true)
    }

    /// Whether `turn_id` is the running turn, and the Chat has not stopped it.
    pub(crate) fn turn_runs(&self, id: &str, turn_id: &str) -> bool {
        self.with(id, |s| {
            s.turn
                .as_ref()
                .is_some_and(|t| t.id == turn_id && !t.stopping)
        }) == Some(true)
    }

    /// Whether the Chat stops a turn of `id`, or did since `before` (its
    /// `stopped_ms` then). A turn also ends without a Stop, for a card say.
    pub(crate) fn stopped_since(&self, id: &str, before: u64) -> bool {
        self.with(id, |s| {
            s.stopped_ms != before || s.turn.as_ref().is_some_and(|t| t.stopping)
        }) != Some(false)
    }

    /// Starts Claude Code when needed and types the message of `turn_id`,
    /// the turn the harness dispatched it with: a turn that started meanwhile
    /// (after a Stop, say) has a message of its own. `entry`: the transcript
    /// entry of the person's message it types, if it types one. `restart`:
    /// the turn runs again after a sign-in error (`Worker::run_again`).
    pub(crate) async fn run_turn(
        self: &Arc<Self>,
        id: &str,
        turn_id: &str,
        message: &Value,
        entry: Option<String>,
        want: Want,
        restart: Option<SignInRestart>,
    ) {
        let (turn_id, started) = match self
            .ensure_claude_for(id, &want, Owner::Turn(turn_id), restart.as_ref())
            .await
        {
            Ok(started) => (turn_id.to_string(), started),
            // The prompt goes in the turn the trust card's answer opened.
            Err(EnsureError::NotTrusted(_)) => {
                match self.trust_then_start(id, turn_id, &want).await {
                    Some(turn) => (turn, true),
                    None => return,
                }
            }
            // Stopped while the launch failed (a daemon that did not answer,
            // say): the Stop is what the turn ends on.
            Err(EnsureError::Failed(reason)) if self.turn_stopping(id, turn_id) => {
                tracing::info!(%reason, "starting Claude Code failed after the turn was stopped: it ends cancelled");
                self.end_turn_of(id, Some(turn_id), "cancelled", json!({}), false)
                    .await;
                return;
            }
            Err(EnsureError::Failed(reason)) => {
                tracing::warn!(%reason, "starting Claude Code failed");
                self.end_turn_of(
                    id,
                    Some(turn_id),
                    "failed",
                    json!({ "reason": format!("{START_FAILED}{reason}"), "error_kind": "agent_exited" }),
                    false,
                )
                .await;
                return;
            }
            Err(EnsureError::Behind) => return,
            Err(EnsureError::Refused(reason)) => {
                tracing::warn!(%reason, "Claude Code cannot run without permission prompts here");
                self.end_turn_of(id, Some(turn_id), "failed", skip_refused(&reason), false)
                    .await;
                return;
            }
            Err(EnsureError::SignInHeld(held)) => {
                self.end_held(id, turn_id, held).await;
                return;
            }
            Err(EnsureError::Stopped) => {
                // Stopped: Claude Code already ended the turn, so no end of
                // its own comes. Replaced: the new turn reported it.
                if self.turn_is(id, turn_id) {
                    self.end_turn_of(id, Some(turn_id), "cancelled", json!({}), false)
                        .await;
                }
                return;
            }
            Err(EnsureError::SignInEnded(failure)) => {
                self.end_sign_in(id, turn_id, failure).await;
                return;
            }
        };
        // Stopped while Claude Code started or the files came: nothing is
        // typed, and the Stop's grace ends the turn as cancelled.
        let stopped = || !self.turn_runs(id, &turn_id);
        let aside = match &restart {
            None => self.still_there(id, &turn_id, started).await,
            Some(_) => None,
        };
        let message = aside.as_ref().unwrap_or(message);
        let Some(said) = unless(stopped, self.prompt_for(id, message)).await else {
            return;
        };
        let text = pane::typed_text(&said);
        if stopped() {
            return;
        }
        if text.trim().is_empty() {
            self.end_turn_of(
                id,
                Some(&turn_id),
                "failed",
                json!({ "reason": "The message was empty when it reached Claude Code." }),
                false,
            )
            .await;
            return;
        }
        // What an agent's sub-agent is handed is a message, whatever turn
        // typed it (a retry, a message from before this check).
        if self.with(id, |s| s.delegated) == Some(true)
            && let Some(why) = crate::cli::delegated::typed_refusal(&said)
        {
            tracing::info!(turn = %turn_id, "nothing typed: {why}");
            self.end_turn_of(
                id,
                Some(&turn_id),
                "failed",
                json!({ "reason": why }),
                false,
            )
            .await;
            return;
        }
        let mut prompt = text.clone();
        let trimmed = text.trim();
        let other_session = other_session(trimmed);
        if matches!(other_session, Some(OtherSession::Command)) {
            tracing::info!(turn = %turn_id, "nothing typed: Claude Code would start a session the Chat doesn't follow");
            self.end_turn_of(
                id,
                Some(&turn_id),
                "failed",
                json!({ "reason": OTHER_SESSION }),
                false,
            )
            .await;
            return;
        }
        // Claude Code runs no command from it, so it is none.
        let slash = other_session.is_none()
            && trimmed.starts_with('/')
            && trimmed
                .chars()
                .nth(1)
                .is_some_and(|c| c.is_ascii_alphabetic());
        if let Some(OtherSession::Sentence(words)) = other_session {
            prompt = words;
        }
        if slash {
            // A slash command: it may answer in the transcript, run as a prompt, or open a screen.
            let rest = &trimmed[1..];
            let (name, args) = rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len()));
            if let Some(target) = crate::cli::catalog::alias(name) {
                prompt = format!("/{target}{args}");
            }
            self.with(id, |s| {
                if let Some(t) = &mut s.turn {
                    t.slash = true;
                }
            });
        }
        // First: a message that is taken back leaves them owed again.
        let mut waited = self.with(id, waited_for_dialog) == Some(true);
        if let Some(pane) = self.pane(id) {
            let stopped = || !self.turn_runs(id, &turn_id);
            self.clear_prompt(id, &pane, waited, stopped).await;
            if stopped() {
                return;
            }
            // Words that kept it stay known. What was taken back can still be drawn,
            // and is not the person's.
            waited = false;
        }
        let earlier = self.earlier_for(id, &prompt, entry.as_deref()).await;
        if !self.turn_runs(id, &turn_id) {
            // Stopped while they were rendered: typed now, they could run into
            // the next message.
            self.with(id, crate::cli::earlier::not_sent);
            return;
        }
        if let Some(earlier) = earlier {
            prompt = format!("{earlier}\n\n{prompt}");
        }
        let typed = match self.pane(id) {
            Some(pane) => {
                let stopped = || !self.turn_runs(id, &turn_id);
                let clear = self.clear_prompt(id, &pane, waited, stopped).await;
                if stopped() {
                    Ok(Entered::Stopped)
                } else if !clear {
                    Ok(Entered::Untyped)
                } else {
                    // Known before the Enter: a short command is over at once.
                    let mut message = Typed::new(&prompt);
                    message.entry = entry.clone();
                    let paste = message.id.clone();
                    self.with(id, |s| s.typed = Some(message));
                    self.save_state();
                    let entered = pane.paste_command_and_enter(&prompt, stopped).await;
                    self.with(id, |s| {
                        pane.note_paste(&prompt, &mut s.pasted);
                        if !matches!(entered, Ok(Entered::Pressed | Entered::Theirs)) {
                            s.typed.take_if(|typed| typed.id == paste);
                        }
                    });
                    self.save_state();
                    entered.map_err(|e| e.to_string())
                }
            }
            None => Err("no terminal attached".to_string()),
        };
        if !matches!(typed, Ok(Entered::Pressed | Entered::Theirs)) {
            self.with(id, crate::cli::earlier::not_sent);
        }
        match typed {
            Ok(entered @ (Entered::Pressed | Entered::Theirs)) => {
                // Handed over: a retry of this turn continues the conversation,
                // and so does the same message handed over again.
                self.with(id, |s| {
                    if s.unsent.as_ref() == Some(message) {
                        s.unsent = None;
                    }
                    s.put_aside = None;
                    if let Some(entry) = &entry {
                        s.typed_entry = Some(entry.clone());
                    }
                    // A card that opened as it was typed kept it.
                    s.behind.retain(|b| match &entry {
                        Some(_) => b.entry != entry,
                        None => b.entry.is_some() || b.message != *message,
                    });
                    if let Some(turn) = s.turn.as_mut().filter(|t| t.id == turn_id) {
                        turn.untyped = false;
                        turn.recovering = false;
                    }
                });
                // One that waited behind a card is saved until now.
                self.save_state();
                // From its Enter on: a dialog that held it back is not the
                // command's to copy and close.
                if slash || entered == Entered::Theirs {
                    self.watch_slash(id, &turn_id, entered == Entered::Pressed);
                }
                // A session resumed as another account asks about it once it
                // takes the message (`owner.rs`).
                let me = self.clone();
                let (id, turn_id) = (id.to_string(), turn_id.clone());
                tokio::spawn(async move { me.watch_account_question(&id, &turn_id).await });
            }
            Ok(Entered::Stopped) => {
                tracing::info!(turn = %turn_id, "turn stopped before its prompt was sent")
            }
            Ok(Entered::Untyped) => {
                tracing::info!(turn = %turn_id, "the person's words stand in the prompt since a dialog; the message is not typed behind them");
                self.save_state();
                let waits = self.with(id, |s| {
                    let last = Some(crate::cli::behind::TRIES - 1);
                    let turn = s.turn.as_ref();
                    turn.is_some_and(|t| t.borrowed && t.waited < last)
                }) == Some(true);
                let reason = if waits {
                    THEIR_WORDS_FIRST
                } else {
                    THEIR_WORDS
                };
                let extra = json!({ "reason": reason });
                self.end_turn_of(id, Some(&turn_id), "failed", extra, false)
                    .await;
            }
            Err(error) => {
                tracing::warn!(%error, "typing the prompt failed");
                self.end_turn_of(
                    id,
                    Some(&turn_id),
                    "failed",
                    json!({ "reason": format!("Could not reach Claude Code: {error}"), "error_kind": "agent_exited" }),
                    false,
                )
                .await;
            }
        }
    }

    /// For a turn with no message of its own (a retry): the stopped one that
    /// still stood in the prompt until now (the worker started again meanwhile,
    /// say). The turn types it, where it would tell Claude to go on with what
    /// Claude doesn't have. `started`: Claude Code just did, with a new prompt.
    async fn still_there(
        self: &Arc<Self>,
        id: &str,
        turn_id: &str,
        started: bool,
    ) -> Option<Value> {
        let has_none = |s: &mut Sess| {
            let turn = s.turn.as_ref().filter(|turn| turn.id == turn_id);
            turn.is_some_and(|turn| !turn.untyped && !turn.stopping)
        };
        if self.with(id, has_none) != Some(true) {
            return None;
        }
        let pane = self.pane(id)?;
        // With the person's words there the turn stops at them by itself, before it types.
        let waited = self.with(id, waited_for_dialog) == Some(true);
        self.clear_prompt(id, &pane, waited, || !self.turn_runs(id, turn_id))
            .await;
        if started {
            // What it kept before is in its transcript.
            self.catch_up(id).await;
        }
        self.with(id, |s| {
            if started && has_none(s) {
                crate::cli::put_back::gone(s, &pane);
            }
            let turn = s.turn.as_mut().filter(|turn| turn.id == turn_id)?;
            let message = user_message(s.put_aside.as_ref()?);
            turn.untyped = true;
            s.unsent = Some(message.clone());
            Some(message)
        })
        .flatten()
    }

    /// The folder is not trusted yet: asks the person on a card, trusts it
    /// the way the terminal would, and starts Claude Code. Answers the turn
    /// that types the prompt once Claude Code runs, if any.
    pub(crate) async fn trust_then_start(
        self: &Arc<Self>,
        id: &str,
        turn_id: &str,
        want: &Want,
    ) -> Option<String> {
        self.with(id, |s| s.owes_unsent = Some(want.clone()));
        let turn = self.trust_and_start(id, turn_id, want).await;
        self.with(id, |s| s.owes_unsent = None);
        turn
    }

    async fn trust_and_start(
        self: &Arc<Self>,
        id: &str,
        turn_id: &str,
        want: &Want,
    ) -> Option<String> {
        let cwd = self.with(id, |s| s.cwd.clone()).unwrap_or_default();
        let question = format!(
            "{}{}",
            crate::cli::cards::TRUST_PREFIX,
            crate::cli::util::random_hex(6)
        );
        let outside = self.outside_projects(&cwd).await;
        let trust = crate::cli::folder::trust_object(&cwd, outside, now_ms());
        // Stopped (or replaced) during the lookups: the card is about a
        // message nobody waits for, and with no turn it would open a wake.
        if !self.turn_runs(id, turn_id) {
            tracing::info!(session = %id, turn = %turn_id, "the turn stopped before its trust card opened; no card");
            return None;
        }
        let request = crate::cli::ask::trust_card(&trust);
        let answer = self
            .open_card(id, &question, request, crate::cli::hooks::Abort::default())
            .await;
        // The asking turn ended when the card opened (not an agent's
        // sub-agent's). A message that answered it runs as a turn already;
        // an answer on the card opens a wake next.
        let answering = self.with(id, |s| s.turn_id()).flatten();
        let allowed = answer
            .as_ref()
            .is_some_and(|a| !a.cancelled && crate::cli::ask::trusts(&card_answer_json(a)));
        // A turn the Chat stopped meanwhile ends on the Stop, not on what
        // failed after it.
        let fail = |reason: String| async move {
            match self
                .with(id, |s| s.turn.as_ref().map(|t| t.stopping))
                .flatten()
            {
                Some(true) => {
                    self.end_turn(id, "cancelled", json!({}), false).await;
                }
                Some(false) => {
                    self.end_turn(id, "failed", json!({ "reason": reason }), false)
                        .await;
                }
                None => {}
            }
        };
        if !allowed {
            self.notice(
                id,
                "Claude Code does not open in a folder you do not trust.",
            )
            .await;
            fail("The folder was not trusted.".into()).await;
            return None;
        }
        // Trusted in the folder the conversation's account runs in, which
        // keeps its own answers (`.claude.json`).
        let config = self.claude_config(id);
        let trusting = bg::trust_folder(&config, Path::new(&cwd)).await;
        match &trusting {
            Ok(Trusting::Answered) => {
                self.notice(id, &format!("Claude Code now trusts the folder {cwd}."))
                    .await
            }
            Ok(Trusting::NotAsked) => {}
            Ok(Trusting::Unanswered(screen)) => {
                tracing::warn!(session = %id, %cwd, %screen, "Claude Code, opened in the folder to trust it, did not ask about it or did not take the answer")
            }
            Err(error) => {
                tracing::warn!(session = %id, %cwd, %error, "trusting the folder failed")
            }
        }
        // A turn with a message of its own to type running by now (sent
        // once the card was answered, or while the folder was trusted) is
        // no answer: it starts Claude Code with its own settings.
        let own_message = self
            .with(id, |s| {
                s.turn
                    .as_ref()
                    .filter(|t| t.id != turn_id && t.want.is_some())
                    .map(|t| t.id.clone())
            })
            .flatten();
        if let Some(turn) = own_message {
            tracing::info!(session = %id, %turn, "a message's turn runs as the trust card's answer comes: it starts Claude Code with its own settings");
            return None;
        }
        // The answer's turn, as captured: one replaced or ended meanwhile
        // starts nothing. With no turn, the wake the answer opens next: a
        // message's turn by then starts Claude Code with its own settings.
        let owner = match answering.as_deref() {
            Some(turn_id) => Owner::Turn(turn_id),
            None => Owner::Wake,
        };
        match self.ensure_claude_for(id, want, owner, None).await {
            Ok(_) => {
                // The prompt about to be typed is the worker's, in the turn the
                // answer opened; one that started otherwise (after a Stop,
                // say) has a prompt of its own.
                let turn = self
                    .with(id, |s| {
                        let t = s.turn.as_mut()?;
                        let opened = match &answering {
                            Some(answering) => t.id == *answering,
                            None => t.wake,
                        };
                        if !opened || t.stopping {
                            return None;
                        }
                        t.prompt_seen = false;
                        Some(t.id.clone())
                    })
                    .flatten();
                if turn.is_none() {
                    tracing::info!(session = %id, "the turn the trust card's answer opened is gone; the prompt is not typed");
                }
                turn
            }
            Err(EnsureError::NotTrusted(said)) => {
                fail(still_not_trusted(
                    &said,
                    &trusting,
                    config.config_dir_env.as_deref(),
                ))
                .await;
                None
            }
            Err(EnsureError::Failed(reason)) => {
                fail(format!("{START_FAILED}{reason}")).await;
                None
            }
            Err(EnsureError::Refused(reason)) => {
                if self.with(id, |s| s.turn.is_some()) == Some(true) {
                    self.end_turn(id, "failed", skip_refused(&reason), false)
                        .await;
                }
                None
            }
            // Only a run again after a sign-in error asks for a restart on
            // its sign-in, which this start is not.
            Err(EnsureError::SignInHeld(_)) => None,
            Err(EnsureError::Behind) => None,
            // Stopped while its account's folder was asked: it ends
            // cancelled at once, as in `run_turn` (not after the Stop's
            // grace).
            Err(EnsureError::Stopped) => {
                let stopped = self
                    .with(id, |s| {
                        s.turn
                            .as_ref()
                            .filter(|t| t.stopping)
                            .filter(|t| answering.as_ref().is_none_or(|a| *a == t.id))
                            .map(|t| t.id.clone())
                    })
                    .flatten();
                if let Some(turn_id) = stopped {
                    self.end_turn_of(id, Some(&turn_id), "cancelled", json!({}), false)
                        .await;
                }
                None
            }
            Err(EnsureError::SignInEnded(failure)) => {
                if let Some(turn_id) = self.with(id, |s| s.turn_id()).flatten() {
                    self.end_sign_in(id, &turn_id, failure).await;
                }
                None
            }
        }
    }

    /// Whether `cwd` is under none of the harness's saved folders and Chat
    /// projects (contract §2); false when the harness cannot say.
    async fn outside_projects(&self, cwd: &str) -> bool {
        let folders = self.call("harness::folders::list", json!({}), 5_000).await;
        let projects = self
            .call("harness::projects::list", json!({ "version": 2 }), 5_000)
            .await;
        let (Ok(folders), Ok(projects)) = (folders, projects) else {
            return false;
        };
        let mut roots: Vec<String> = folders["folders"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f["path"].as_str().map(str::to_string))
            .collect();
        roots.extend(
            projects["projects"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|p| p["folders"].as_array().cloned().unwrap_or_default())
                .filter_map(|f| f.as_str().map(str::to_string)),
        );
        crate::cli::folder::outside_all(cwd, &roots)
    }

    /// Ends the running turn. `keep_cards`: the turn ends because a card
    /// opened, which stays open for its answer.
    pub async fn end_turn(
        self: &Arc<Self>,
        id: &str,
        status: &str,
        extra: Value,
        keep_cards: bool,
    ) {
        self.end_turn_of(id, None, status, extra, keep_cards).await
    }

    /// [`Self::end_turn`], of the turn `expected` only, when one is named:
    /// checked as the turn is taken, so a turn that replaced it goes on.
    pub(crate) async fn end_turn_of(
        self: &Arc<Self>,
        id: &str,
        expected: Option<&str>,
        status: &str,
        extra: Value,
        keep_cards: bool,
    ) {
        self.end_turn_as(id, expected, false, status, extra, keep_cards)
            .await;
    }

    /// [`Self::end_turn_of`]. `left`: only a turn left behind
    /// (`end_left_turn`) that the person has not stopped, as it is taken.
    async fn end_turn_as(
        self: &Arc<Self>,
        id: &str,
        expected: Option<&str>,
        left: bool,
        status: &str,
        extra: Value,
        keep_cards: bool,
    ) {
        // Claude Code's own end of the turn that failed on its sign-in,
        // late (its Stop after its error entry): the turn waits to run again.
        let waits = self.with(id, |s| {
            s.turn
                .as_ref()
                .is_some_and(|t| t.recovering && expected.is_none_or(|e| e == t.id))
        });
        if status == "completed" && waits == Some(true) {
            tracing::info!(session = %id, "an end of the turn that failed on Claude Code's sign-in came late: the turn waits to run again");
            return;
        }
        // A turn that failed on Claude Code's sign-in runs again where its
        // account's sign-in lives now, once, instead of ending.
        let mut status = status;
        let claimed;
        let expected = if status != "cancelled" && !keep_cards && !left {
            match self
                .run_again_after_sign_in(id, expected, status, &extra)
                .await
            {
                Recovery::NotMine => expected,
                Recovery::Running | Recovery::Gone => return,
                // Only that turn ends: one that replaced it meanwhile goes on.
                Recovery::End { turn_id, cancelled } => {
                    if cancelled {
                        status = "cancelled";
                    }
                    claimed = turn_id;
                    Some(claimed.as_str())
                }
            }
        } else {
            expected
        };
        let mut dropped = false;
        // For a cancelled end: the queue goes on after a switch of the account, and is
        // held when somebody stopped Claude Code, in its terminal or with a card's
        // Stop. For its own stops the harness does not look at this.
        let mut stopped_by = "person";
        let Some((turn, asks, failure, model)) = self
            .with(id, |s| {
                if expected.is_some_and(|e| s.turn.as_ref().is_none_or(|t| t.id != e)) {
                    return None;
                }
                let turn = s.turn.take_if(|t| !left || (t.left && !t.stopping))?;
                if turn.left {
                    s.left_ended = Some(turn.id.clone());
                }
                if turn.switched {
                    stopped_by = "switch";
                }
                dropped =
                    status != "cancelled" && !keep_cards && crate::cli::behind::put_back(s, &turn);
                s.last_end = Some(LastEnd {
                    at: now_ms(),
                    wake: turn.wake,
                });
                let asks = if keep_cards {
                    Vec::new()
                } else {
                    std::mem::take(&mut s.asks)
                };
                let model = s.launch.as_ref().and_then(|l| l.model.clone());
                // A turn that ends for a card goes on after its answer.
                let failure = if keep_cards { None } else { s.failure.take() };
                Some((turn, asks, failure, model))
            })
            .flatten()
        else {
            return;
        };
        if turn.waited.is_some() {
            // Stopped or dropped, it is not typed by the next worker.
            self.save_state();
        }
        if dropped {
            let (me, id) = (self.clone(), id.to_string());
            tokio::spawn(async move { me.notice(&id, crate::cli::steer::LOST).await });
        }
        // A limit names the account the request went out as; Claude Code's
        // sign-in error says where to sign the account in.
        let failure = match failure {
            Some(failure) if status != "cancelled" => {
                let failure = self.name_limit(id, failure).await;
                Some(self.turn_failure(id, failure, turn.sign_in_retried).await)
            }
            // Any other failed end that quotes Claude Code's own sign-in
            // words (its start, a dialog it showed) fails the same way.
            None if status == "failed" && quotes_sign_in(&extra) => {
                Some(self.sign_in_failure(id, turn.sign_in_retried).await)
            }
            _ => None,
        };
        // A limit, an account without a token, an API error: the turn fails,
        // with the row the Chat draws (its limit card, for a limit). Stopped,
        // it is cancelled all the same.
        let (status, extra) = match failure {
            Some(failure) if status != "cancelled" => {
                tracing::info!(turn = %turn.id, code = failure.code(), "the turn failed");
                self.write(
                    "session::append",
                    json!({
                        "session_id": id,
                        "entry_id": format!("cc_e_{}", turn.id),
                        "custom": failure.row(model.as_deref()),
                        "origin": { "turn_id": turn.id },
                    }),
                )
                .await;
                let reason = failure.reason();
                let mut failed = json!({ "reason": reason, "result_error": reason, "failure": failure.report() });
                // Claude Code gone (a start that failed) stays so.
                if let Some(kind) = extra.get("error_kind") {
                    failed["error_kind"] = kind.clone();
                }
                ("failed", failed)
            }
            _ if status == "failed" => {
                let extra = self.write_failed(id, &turn, model.as_deref(), extra).await;
                ("failed", extra)
            }
            _ => (status, extra),
        };
        if !keep_cards {
            // A card the turn leaves open has nobody left to answer it, also one
            // a previous worker opened (the harness keeps it open after the turn).
            // Claude Code gone, its hook went with it; anything else stopped the turn.
            let gone = extra["error_kind"] == "agent_exited";
            let reason = if gone {
                crate::cli::cards::WITHDRAW_HOOK_GONE
            } else {
                crate::cli::cards::WITHDRAW_TURN_STOPPED
            };
            let stopped = status == "cancelled";
            let mut questions = Vec::new();
            // A held message waits in the terminal, whatever turn ends; it
            // goes with Claude Code.
            if gone && let Some(held) = self.with(id, |s| s.held.clone()).flatten() {
                self.held_gone(id, &held.question);
            }
            for (question, mut pending) in asks {
                questions.push(question);
                if let Some(tx) = pending.tx.take() {
                    let _ = tx.send(Some(crate::cli::sess::CardAnswer {
                        cancelled: true,
                        stopped,
                        gone,
                        ..Default::default()
                    }));
                }
            }
            let (me, sid, tid) = (self.clone(), id.to_string(), turn.id.clone());
            // Awaited before the end is reported: the harness counts the open
            // cards then. A task, so the withdrawals go on when the wait runs out.
            let withdrawn = tokio::spawn(async move {
                let withdraw = async |question: &str| {
                    let payload =
                        json!({ "session_id": sid, "question_id": question, "reason": reason });
                    // An error is a card that closed meanwhile, or no harness.
                    if let Err(error) = me.call("harness::ask::withdraw", payload, 10_000).await {
                        tracing::debug!(%error, %question, "a card of the ended turn was not withdrawn");
                    }
                };
                // Together: a slow withdrawal does not use up the others' wait.
                let own = futures::future::join_all(questions.iter().map(|q| withdraw(q)));
                // An own card still listed is asked for again: its first
                // withdrawal may have run ahead of the card's opening.
                let listed = async {
                    let Ok(list) = me.open_asks(&sid).await else {
                        return;
                    };
                    let left = (list["entries"].as_array().into_iter().flatten())
                        .filter(|e| e["state"] == "open" && e["turn_id"] == tid.as_str())
                        .filter_map(|e| e["question_id"].as_str())
                        .filter(|q| gone || !q.starts_with(crate::cli::held::MSG_PREFIX));
                    futures::future::join_all(left.map(&withdraw)).await;
                };
                tokio::join!(own, listed);
            });
            if tokio::time::timeout(Duration::from_millis(WITHDRAW_WAIT_MS), withdrawn)
                .await
                .is_err()
            {
                tracing::warn!(turn = %turn.id, "the turn's cards are not withdrawn yet; reporting its end anyway");
            }
        }
        let mut end = end_report(id, &turn, status, extra);
        if status == "cancelled" {
            end["stopped_by"] = json!(stopped_by);
        }
        self.send_end(end).await;
        // A name the harness did not take goes out again.
        self.queue_name(id, None);
    }

    /// The Chat's row for a turn that fails for a reason of the worker's own
    /// (Claude Code did not start, a folder it does not trust), and what its
    /// end reports: `extra`, with the reason as the `result_error` the apps
    /// read. The harness writes no row for a worker's turn (chat-harnesses
    /// §8): with none here the turn would just stop, and the reason show
    /// nowhere in the conversation. The row takes the entry id the harness
    /// gives a failed turn's, which the Chat's own row for the end has too.
    async fn write_failed(
        &self,
        id: &str,
        turn: &Turn,
        model: Option<&str>,
        mut extra: Value,
    ) -> Value {
        if extra["reason"].as_str().is_none_or(|r| r.trim().is_empty()) {
            extra["reason"] = json!("Claude Code ended the turn and did not say why.");
        }
        if extra["result_error"].is_null() {
            extra["result_error"] = extra["reason"].clone();
        }
        // It may quote the terminal: no hidden text.
        let reason = extra["reason"].as_str().unwrap_or_default();
        let reason = crate::cli::labels::sanitize(reason, true);
        let mut data = json!({
            "code": extra["failure"]["code"].as_str().unwrap_or(TURN_FAILED_CODE),
            "summary": reason,
            "provider": PROVIDER,
            "retryable": extra["failure"]["retryable"].as_bool().unwrap_or(true),
            "timestamp": now_ms(),
        });
        if let Some(model) = model {
            data["model"] = json!(model);
        }
        self.write(
            "session::append",
            json!({
                "session_id": id,
                "entry_id": format!("e_{}_error", turn.id),
                "custom": { "custom_type": "error", "data": data },
                "origin": { "turn_id": turn.id },
            }),
        )
        .await;
        extra
    }

    /// Sends a turn's end (`end_report`) to the harness, again until it
    /// answers.
    async fn send_end(self: &Arc<Self>, payload: Value) {
        let (turn, status) = (payload["turn_id"].clone(), payload["status"].clone());
        match self
            .call("harness::turn::report", payload.clone(), 10_000)
            .await
        {
            Ok(answer) => {
                tracing::info!(%turn, %status, stale = answer["stale"] == true, "turn ended")
            }
            Err(error) => {
                tracing::warn!(%error, %turn, "harness::turn::report failed; sending it again");
                let me = self.clone();
                tokio::spawn(async move { me.report_again(payload).await });
            }
        }
    }

    /// Ends `turn`, failed on Claude Code's sign-in, which a new turn
    /// replaced while it waited to run again (`on_turn`): its row and its
    /// end, the new turn left as it is.
    async fn end_replaced(self: &Arc<Self>, id: &str, turn: Turn) {
        let failure = crate::cli::accounts::Failure::Api {
            message: crate::cli::accounts::replaced_before_running_again(
                turn.sign_in_label.as_deref(),
            ),
        };
        let model = self
            .with(id, |s| s.launch.as_ref().and_then(|l| l.model.clone()))
            .flatten();
        self.write(
            "session::append",
            json!({
                "session_id": id,
                "entry_id": format!("cc_e_{}", turn.id),
                "custom": failure.row(model.as_deref()),
                "origin": { "turn_id": turn.id },
            }),
        )
        .await;
        let reason = failure.reason();
        let extra =
            json!({ "reason": reason, "result_error": reason, "failure": failure.report() });
        self.send_end(end_report(id, &turn, "failed", extra)).await;
    }

    /// Ends the turn `turn_id`, which runs again after a sign-in error, when
    /// Claude Code is still at work and is neither cut nor typed into
    /// (`EnsureError::SignInHeld`).
    async fn end_held(self: &Arc<Self>, id: &str, turn_id: &str, held: Held) {
        let label = self
            .with(id, |s| {
                s.turn
                    .as_ref()
                    .filter(|t| t.id == turn_id)
                    .and_then(|t| t.sign_in_label.clone())
            })
            .flatten()
            .unwrap_or_else(|| "of this conversation".to_string());
        let message = match held {
            Held::AtWork => crate::cli::accounts::restart_held(&label),
            Held::Unseen => crate::cli::accounts::restart_unseen(&label),
            Held::Unstopped => crate::cli::accounts::restart_unstopped(&label),
            Held::Unread => crate::cli::accounts::restart_unread(&label),
            Held::Late => crate::cli::accounts::restart_late(&label),
            Held::Relocated => crate::cli::accounts::restart_relocated(&label),
        };
        let failure = crate::cli::accounts::Failure::Written { message };
        self.end_sign_in(id, turn_id, failure).await;
    }

    /// Whether the restart on its sign-in `restart` asked for still goes on,
    /// checked right before something of the session changes: not when its
    /// turn was stopped or replaced (`Stopped`), nor when the proxy
    /// saw a limit or an account failure for it meanwhile, which the turn
    /// ends on (`SignInEnded`).
    fn restart_still_wanted(&self, id: &str, restart: &SignInRestart) -> Result<(), EnsureError> {
        if !self.turn_runs(id, &restart.turn_id) {
            tracing::info!(session = %id, turn = %restart.turn_id, "the turn stopped before Claude Code restarted on its sign-in: nothing restarts");
            return Err(EnsureError::Stopped);
        }
        let seen = self
            .with(id, |s| {
                s.turn
                    .as_ref()
                    .filter(|t| t.id == restart.turn_id)
                    .and(s.failure.clone())
                    .filter(|f| proxy_failure(Some(f)))
            })
            .flatten();
        if let Some(failure) = seen {
            tracing::info!(session = %id, turn = %restart.turn_id, code = failure.code(), "the proxy saw a limit or an account failure before Claude Code restarted on its sign-in: the turn ends on it");
            return Err(EnsureError::SignInEnded(failure));
        }
        Ok(())
    }

    /// Runs `step` to its end (a lookup, a wait for the launch lock, a stop,
    /// a move: never cut short) and, should the Chat stop the turn
    /// `asking` meanwhile, ends it cancelled at once: nothing of it reached
    /// Claude Code yet, and the Stop's grace would take seconds. With
    /// whether it ended it, after which the launch starts nothing.
    async fn watching_stop<T>(
        self: &Arc<Self>,
        id: &str,
        asking: Option<&str>,
        step: impl std::future::Future<Output = T>,
    ) -> (T, bool) {
        tokio::pin!(step);
        let mut ended = false;
        loop {
            tokio::select! {
                out = &mut step => return (out, ended),
                () = tokio::time::sleep(Duration::from_millis(100)), if !ended && asking.is_some() => {
                    if let Some(turn_id) = asking.filter(|t| self.turn_stopping(id, t)) {
                        tracing::info!(session = %id, turn = %turn_id, "the turn stopped before Claude Code started for it: it ends cancelled now, and nothing starts");
                        self.end_turn_of(id, Some(turn_id), "cancelled", json!({}), false)
                            .await;
                        ended = true;
                    }
                }
            }
        }
    }

    /// For a launch that is no restart on its sign-in: the turn that asked
    /// for it, if any, still runs. Stopped by the Chat, ended or replaced
    /// meanwhile, nothing of the session changes and nothing starts
    /// (`Stopped`): the turn ends cancelled (`Worker::run_turn`), and the
    /// next one starts Claude Code as any. For no turn ([`Owner::Wake`]), a
    /// turn that runs and is not the wake (a message's) starts Claude Code
    /// with its own `want` instead; one left behind (`end_left_turn`) starts
    /// nothing.
    fn launch_still_wanted(
        &self,
        id: &str,
        owner: Owner<'_>,
        asking: Option<&str>,
    ) -> Result<(), EnsureError> {
        if matches!(owner, Owner::Wake) {
            let message = self
                .with(id, |s| {
                    let turn = s.turn.as_ref().filter(|t| !t.wake && !t.left);
                    turn.map(|t| t.id.clone())
                })
                .flatten();
            if let Some(turn_id) = message {
                tracing::info!(session = %id, turn = %turn_id, "a message's turn runs before the trust card's answer started Claude Code: it starts it with its own settings");
                return Err(EnsureError::Stopped);
            }
        }
        match asking {
            Some(turn_id) if !self.turn_runs(id, turn_id) => {
                tracing::info!(session = %id, turn = %turn_id, "the turn stopped before Claude Code started for it: nothing starts");
                Err(EnsureError::Stopped)
            }
            _ => Ok(()),
        }
    }

    /// For a restart on its sign-in of the pinned `account`, whose sign-in
    /// the launch found in `folder` (`None`: the slot, it being the global
    /// account): tmux, asked again right before the conversation moves
    /// there and before Claude Code starts there, still says so. Made
    /// global, or no longer global, by then (the sign-in in that folder
    /// is another account's, or none) holds the restart
    /// (`Held::Relocated`); no answer within the wait holds it too
    /// (`Held::Late`); no sign-in ends the turn on that (`SignInEnded`).
    async fn place_still_holds(
        self: &Arc<Self>,
        id: &str,
        restart: &SignInRestart,
        account: &str,
        folder: Option<&Path>,
        asking: Option<&str>,
    ) -> Result<(), EnsureError> {
        // Within what is left of the wait, and only within it (not tmux's
        // own seconds for a question): no answer by then, or one after it,
        // authorizes nothing, and the turn holds as late.
        let (asked, ended) = self
            .watching_stop(
                id,
                asking,
                tokio::time::timeout(restart.left(), self.accounts.sign_in(Some(account))),
            )
            .await;
        if ended {
            return Err(EnsureError::Stopped);
        }
        let Some(asked) = asked.ok().filter(|_| !restart.left().is_zero()) else {
            tracing::info!(session = %id, turn = %restart.turn_id, %account, "tmux did not say within the wait where the pinned account's sign-in is: nothing starts");
            return Err(EnsureError::SignInHeld(Held::Late));
        };
        match crate::cli::accounts::sign_in_read(Some(account), asked) {
            Ok(place) if crate::cli::folder::sign_in_folder(&place.home).as_deref() == folder => {
                Ok(())
            }
            Ok(place) => {
                tracing::info!(session = %id, turn = %restart.turn_id, %account, was = ?folder, home = ?place.home, "the pinned account changed place before Claude Code restarted on its sign-in: nothing starts");
                Err(EnsureError::SignInHeld(Held::Relocated))
            }
            Err(end) => {
                tracing::info!(session = %id, turn = %restart.turn_id, %account, "the pinned account has no sign-in any more: nothing starts");
                Err(EnsureError::SignInEnded(end.into_failure()))
            }
        }
    }

    /// Ends the turn `turn_id`, which was to run again after a sign-in
    /// error and does not, failed on `failure`: only that turn. Stopped
    /// meanwhile (a Stop while its launch decided, or tmux was asked), it
    /// ends cancelled, as a Stop does: Claude Code already ended it.
    async fn end_sign_in(
        self: &Arc<Self>,
        id: &str,
        turn_id: &str,
        failure: crate::cli::accounts::Failure,
    ) {
        // Its words are the worker's (where to sign in, why it held): they
        // are never read again as Claude Code's own sign-in error.
        let failure = match failure {
            crate::cli::accounts::Failure::Api { message } => {
                crate::cli::accounts::Failure::Written { message }
            }
            other => other,
        };
        let stopped = self.with(id, |s| match &s.turn {
            Some(turn) if turn.id == turn_id && turn.stopping => true,
            Some(turn) if turn.id == turn_id => {
                // A limit or an account failure the proxy saw meanwhile
                // is what the turn ends on.
                if !proxy_failure(s.failure.as_ref()) {
                    s.failure = Some(failure);
                }
                false
            }
            _ => false,
        });
        if stopped == Some(true) {
            tracing::info!(session = %id, turn = %turn_id, "the turn that was to run again after its sign-in error was stopped meanwhile");
            self.end_turn_of(id, Some(turn_id), "cancelled", json!({}), false)
                .await;
            return;
        }
        self.end_turn_of(id, Some(turn_id), "failed", json!({}), false)
            .await;
    }

    /// A turn that ended on Claude Code's sign-in error and was not stopped
    /// (an agent's sub-agent too): its error entry (`isApiErrorMessage`), or
    /// a start of Claude Code that failed with its sign-in phrasing. When
    /// tmux, asked anew, says its account holds a sign-in where that sign-in
    /// lives now (`accounts.rs`), Claude Code restarts there and the same
    /// turn runs again, as `harness::retry` runs a failed one: no new
    /// message, Claude Code goes on from its transcript (or types the
    /// message it never got). A sign-in in another folder moves the
    /// conversation there first, as any move does, and a restart in the
    /// same folder has Claude Code read the sign-in anew (a token swapped
    /// under a running process, a revoked one tmux renewed). Once per turn:
    /// a second sign-in error ends it, and so does one in a slash command's
    /// turn, or in one left behind. When it does not run again, its failure
    /// says where to sign the account in; stopped meanwhile, it ends
    /// cancelled.
    async fn run_again_after_sign_in(
        self: &Arc<Self>,
        id: &str,
        expected: Option<&str>,
        status: &str,
        extra: &Value,
    ) -> Recovery {
        use crate::cli::accounts::{Failure, SignInEnd, says_claude_codes_sign_in, sign_in_error};
        let start_failed = status == "failed"
            && extra["reason"]
                .as_str()
                .is_some_and(|r| r.starts_with(START_FAILED) && says_claude_codes_sign_in(r));
        let claimed = self
            .with(id, |s| {
                let failed = match &s.failure {
                    Some(Failure::Api { message }) => sign_in_error(message).is_some(),
                    None => start_failed,
                    Some(_) => false,
                };
                let turn = s
                    .turn
                    .as_mut()
                    .filter(|t| failed && expected.is_none_or(|e| e == t.id))?;
                // Being stopped: it ends cancelled, whatever Claude Code said.
                if turn.stopping {
                    return Some(Err(turn.id.clone()));
                }
                // A slash command's turn is not one `continue` runs again. One
                // left behind may be handed over yet, with a message of its own.
                if turn.slash || turn.left || turn.sign_in_retried {
                    return None;
                }
                // Claimed before tmux is asked: another end of this turn
                // meanwhile ends it as it is, and a new turn reports it.
                turn.sign_in_retried = true;
                turn.recovering = true;
                Some(Ok(turn.id.clone()))
            })
            .flatten();
        let turn_id = match claimed {
            None => return Recovery::NotMine,
            Some(Err(turn_id)) => {
                return Recovery::End {
                    turn_id,
                    cancelled: true,
                };
            }
            Some(Ok(turn_id)) => turn_id,
        };
        let end = self.sign_in_end(id, false).await;
        // What the end found, written in the same look at the session that
        // finds the turn still this one and not being stopped: a turn that
        // replaced it meanwhile (the new turn reported it) is left as it is.
        // A failure the proxy saw meanwhile (a limit, an account without a
        // token) won over Claude Code's error: the turn ends on it.
        let ends = match &end {
            SignInEnd::RunAgain { .. } => None,
            other => Some(other.clone().into_failure()),
        };
        let commit = self
            .with(id, |s| {
                let Some(turn) = s.turn.as_mut().filter(|t| t.id == turn_id) else {
                    return Commit::Gone;
                };
                if turn.stopping {
                    return Commit::Stopped;
                }
                let won = proxy_failure(s.failure.as_ref());
                if won || ends.is_some() {
                    if !won && let Some(failure) = ends {
                        s.failure = Some(failure);
                    }
                    turn.recovering = false;
                    return Commit::End;
                }
                // What it types next is this turn's own prompt again.
                turn.prompt_seen = false;
                turn.idle_since = None;
                turn.held = false;
                turn.started_at = now_ms();
                turn.untyped = s.unsent.is_some();
                if let SignInEnd::RunAgain { label, .. } = &end {
                    turn.sign_in_label = Some(label.clone());
                }
                // A turn with no Chat setting of its own (typed in the
                // terminal) asks nothing, as any turn that does not say: a
                // start with flags takes the bypass flag from what is
                // configured now, a resume with no flag keeps the options the
                // daemon saved, and nothing is taken for the person's consent.
                let want = turn.want.clone().unwrap_or_default();
                let entry = turn.entry.clone().filter(|_| s.unsent.is_some());
                s.failure = None;
                Commit::Again {
                    message: s.unsent.clone().unwrap_or_else(retry_message),
                    entry,
                    want,
                }
            })
            .unwrap_or(Commit::Gone);
        let (message, entry, want) = match commit {
            Commit::Gone => return Recovery::Gone,
            Commit::Stopped => {
                tracing::info!(session = %id, turn = %turn_id, "the turn that failed on Claude Code's sign-in was stopped meanwhile");
                return Recovery::End {
                    turn_id,
                    cancelled: true,
                };
            }
            Commit::End => {
                tracing::info!(session = %id, turn = %turn_id, "the turn failed on Claude Code's sign-in, and does not run again (its account has no sign-in to run on, or another failure won)");
                return Recovery::End {
                    turn_id,
                    cancelled: false,
                };
            }
            Commit::Again {
                message,
                entry,
                want,
            } => (message, entry, want),
        };
        let SignInEnd::RunAgain { label, moved, home } = end else {
            unreachable!("only a run again commits a run again");
        };
        tracing::info!(
            session = %id, turn = %turn_id, account = %label, moved,
            "the turn failed on Claude Code's sign-in and its account is signed in: Claude Code restarts where the sign-in lives now, and the turn runs again"
        );
        let again = RunAgain {
            id: id.to_string(),
            turn_id,
            message,
            entry,
            want,
            label,
            home,
        };
        tokio::spawn(self.clone().run_again(again));
        Recovery::Running
    }

    /// Runs the turn `turn_id` again after a sign-in error, on a Claude Code
    /// that restarts (`EnsureError::SignInHeld`: never typed into the
    /// process that refused the sign-in). Waits for Claude Code's daemon to
    /// list the session idle (it just ended the failed turn), for at most
    /// [`SIGN_IN_IDLE_MS`]; one that only waits on a dialog or a prompt (the
    /// sign-in's, most likely) restarts all the same. The launch, which
    /// decides (`Worker::ensure_claude_for`), looks again within what is
    /// left of that wait. Still at work past it (a turn of its own, a
    /// sub-agent), it is never cut: the turn fails, to be retried. Stopped
    /// or replaced meanwhile, it does not run again (the Stop ends it
    /// cancelled; a new turn reported it). (Boxed: the turn it runs may end
    /// here again.)
    fn run_again(self: Arc<Self>, again: RunAgain) -> futures::future::BoxFuture<'static, ()> {
        Box::pin(async move {
            let RunAgain {
                id,
                turn_id,
                message,
                entry,
                want,
                label,
                home,
            } = again;
            let until = now_ms() + SIGN_IN_IDLE_MS;
            let way = match self.restart_way(&id, &turn_id, until).await {
                Some(way) if self.turn_runs(&id, &turn_id) => way,
                _ => {
                    // Stopped meanwhile: Claude Code already ended the turn,
                    // so no end of its own comes. Replaced: reported.
                    tracing::info!(session = %id, turn = %turn_id, "the turn stopped before it ran again");
                    if self.turn_is(&id, &turn_id) {
                        self.end_turn_of(&id, Some(&turn_id), "cancelled", json!({}), false)
                            .await;
                    }
                    return;
                }
            };
            if let Err(held) = way {
                tracing::info!(session = %id, turn = %turn_id, ?held, "Claude Code is not seen idle: the turn that failed on its sign-in does not run again on it");
                self.end_held(&id, &turn_id, held).await;
                return;
            }
            let restart = SignInRestart {
                turn_id: turn_id.clone(),
                label,
                until,
                home,
            };
            self.run_turn(&id, &turn_id, &message, entry, want, Some(restart))
                .await;
        })
    }

    /// Whether the turn `turn_id` may run again after a sign-in error: `None`
    /// when it stopped or was replaced meanwhile; `Some(Err(held))` when, at
    /// `until` (ms), Claude Code was last seen at work, or its daemon could
    /// not say by then (each listing is bounded by what is left of the
    /// wait); else `Some(Ok(()))`: idle, gone, or only waiting on a dialog
    /// (never a permission prompt), which the launch reads on its terminal.
    /// A Stop while the daemon is asked ends the turn at once (`None`).
    pub(crate) async fn restart_way(
        self: &Arc<Self>,
        id: &str,
        turn_id: &str,
        until: u64,
    ) -> Option<Result<(), Held>> {
        let Some(bg_id) = self.with(id, |s| s.bg.clone()).flatten() else {
            return Some(Ok(()));
        };
        let config = self.claude_config(id);
        let left = || Duration::from_millis(until.saturating_sub(now_ms()));
        // What the last look saw: nothing yet, or no answer, says nothing.
        let mut held = Held::Unseen;
        loop {
            if !self.turn_runs(id, turn_id) {
                return None;
            }
            if left().is_zero() {
                return Some(Err(held));
            }
            let working = self.running_subagents(id) > 0;
            let (found, ended) = self
                .watching_stop(
                    id,
                    Some(turn_id),
                    bg::find_strict_within(&config, &bg_id, left()),
                )
                .await;
            if ended {
                return None;
            }
            // An answer at or past the wait's end decides nothing: the last
            // one in time stands.
            if left().is_zero() {
                return Some(Err(held));
            }
            match found {
                Ok(None) if !working => return Some(Ok(())),
                // Idle by its row: the launch reads its terminal too
                // (`pane::other_choice`) before it stops anything.
                Ok(Some(row)) if !working && !row.busy() => return Some(Ok(())),
                Ok(Some(row)) if !working && row.only_waits() && !row.waits_on_permission() => {
                    tracing::info!(session = %id, turn = %turn_id, waiting_for = ?row.waiting_for, status = ?row.status, "Claude Code only waits on a dialog after its sign-in error: the launch reads it");
                    return Some(Ok(()));
                }
                Ok(_) => held = Held::AtWork,
                // No answer leaves what the last one said.
                Err(error) => {
                    tracing::debug!(session = %id, turn = %turn_id, %error, "Claude Code's daemon could not say whether the session is idle");
                }
            }
            if left().is_zero() {
                return Some(Err(held));
            }
            tokio::time::sleep(left().min(Duration::from_millis(300))).await;
        }
    }

    /// Sends a turn's end again until the harness answers, however long it
    /// is away: until then it keeps the turn running (its liveness pass
    /// leaves the turns of a worker that is still there alone) and refuses a
    /// retry as busy. An answer that says stale (a later turn runs, or the
    /// conversation is gone) ends it too, as does a moot end ([`report_moot`]).
    async fn report_again(self: Arc<Self>, payload: Value) {
        let session_id = payload["session_id"].as_str().unwrap_or_default();
        let turn_id = payload["turn_id"].as_str().unwrap_or_default();
        for attempt in 0.. {
            sleep_ms(report_delay(attempt)).await;
            if report_moot(self.with(session_id, |s| s.turn_id()), turn_id) {
                tracing::info!(turn = %turn_id, "the turn's end is moot now; no longer sent");
                return;
            }
            match self
                .call("harness::turn::report", payload.clone(), 10_000)
                .await
            {
                Ok(answer) => {
                    tracing::info!(turn = %turn_id, stale = answer["stale"] == true, "turn end reported");
                    // The harness is back: a name it missed goes out again.
                    self.queue_name(session_id, None);
                    return;
                }
                Err(error) if attempt + 1 == REPORT_RETRY_MS.len() => tracing::warn!(
                    %error, turn = %turn_id,
                    "the turn's end still does not reach the harness; sending it again every {} s",
                    report_delay(attempt) / 1000
                ),
                Err(error) => tracing::debug!(%error, "harness::turn::report failed again"),
            }
        }
    }

    /// `<ns>::harness::cancel`: Escape in the session, then the turn ends
    /// (as cancelled) when Claude Code does not say so first.
    pub async fn on_cancel(self: &Arc<Self>, payload: Value) -> Value {
        let id = payload["session_id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let turn_id = payload["turn_id"].as_str().unwrap_or_default().to_string();
        // Marked first: a prompt still on its way is not sent after this.
        let stopping = self.with(&id, |s| match &mut s.turn {
            Some(t) if t.id == turn_id => {
                t.stopping = true;
                s.stopped_ms = now_ms();
                true
            }
            _ => false,
        });
        if stopping != Some(true) {
            return json!({ "cancelling": false });
        }
        // Never into a held message's dialog, which it would decline.
        let pressed = match self.pane(&id).map(|pane| pane.escape()) {
            Some(Ok(pressed)) => pressed,
            // No terminal to press it in.
            _ => {
                self.with(&id, |s| {
                    !crate::cli::message::waits(s) && s.stop_owed.is_none()
                }) == Some(true)
            }
        };
        if !pressed {
            tracing::info!(session = %id, turn = %turn_id, "stopped while Claude Code asks about a held message: Claude stops at its next tool call");
        }
        self.with(&id, |s| {
            s.stop_owed = (!pressed).then(|| crate::cli::message::Owed::now(s));
            if pressed {
                crate::cli::put_back::stopped(s);
            }
        });
        self.save_state();
        let me = self.clone();
        if self.pane(&id).is_none() && self.followed_in_terminal(&id).is_some() {
            let (me, id) = (self.clone(), id.clone());
            tokio::spawn(async move { me.notice(&id, crate::cli::adopt::STOP_THERE).await });
        }
        let dropped = self.forget_behind(&id, "stopped");
        if dropped > 0 {
            let (me, id) = (self.clone(), id.clone());
            tokio::spawn(async move { me.notice(&id, crate::cli::behind::STOPPED).await });
        }
        tokio::spawn(async move {
            // Put back in the prompt: Claude Code stopped, and says no more.
            let until = now_ms() + CANCEL_GRACE_MS;
            while me.turn_is(&id, &turn_id) && now_ms() < until {
                sleep_ms(100).await;
                if let Some(pane) = me.pane(&id)
                    && me.take_back(&id, &pane, true).await
                {
                    break;
                }
                // The look at the terminal, once a second, was faster.
                let taken = |s: &mut Sess| s.turn.as_ref().is_some_and(|turn| turn.taken_back);
                if me.with(&id, taken) == Some(true) {
                    break;
                }
            }
            if me.turn_is(&id, &turn_id) {
                me.end_turn(&id, "cancelled", json!({}), false).await;
            }
        });
        json!({ "cancelling": true })
    }

    // -----------------------------------------------------------------------
    // Output that starts without a prompt (a background task ending, a wake-up)

    /// Ends the wake `turn_id` that met Claude Code's sign-in error, a
    /// moment later (D396): Claude Code writes no end of its own for it.
    /// Its end runs it again where the account's sign-in lives now
    /// (`run_again_after_sign_in`): Claude Code there is typed
    /// [`RETRY_PROMPT`], as any turn that failed on its sign-in, since the
    /// notification that woke it alone does not start it again. The Chat
    /// does not show that message, so a notice says Claude Code was asked
    /// to go on (`ensure_claude_for`). A turn that ended or ran again
    /// meanwhile is left as it is; one that meets the error again after it
    /// ran again ends then (it runs again only once).
    pub(crate) fn end_failed_wake_soon(self: &Arc<Self>, id: &str, turn_id: &str) {
        let (me, id, turn_id) = (self.clone(), id.to_string(), turn_id.to_string());
        // Whether this error came after the run again: a timer from before
        // it is stale, one from after it ends the turn.
        let retried = self
            .with(&id, |s| {
                s.turn
                    .as_ref()
                    .is_some_and(|t| t.id == turn_id && t.sign_in_retried)
            })
            .unwrap_or(false);
        tokio::spawn(async move {
            sleep_ms(WAKE_FAILURE_END_MS).await;
            let waits = me
                .with(&id, |s| {
                    s.turn
                        .as_ref()
                        .is_some_and(|t| t.id == turn_id && t.wake && t.sign_in_retried == retried)
                        && s.failure.is_some()
                })
                .unwrap_or(false);
            if waits {
                tracing::info!(session = %id, turn = %turn_id, "a turn Claude Code started by itself met its sign-in error: it ends, and runs again where the sign-in is");
                me.end_turn_of(&id, Some(&turn_id), "completed", json!({}), false)
                    .await;
            }
        });
    }

    /// Whether Claude Code is answering with no Chat turn for it, and none on the way.
    pub fn needs_wake(&self, id: &str) -> bool {
        self.with(id, |s| {
            // A card waiting for its answer: Claude Code is still in the turn that asked.
            s.parent.is_none()
                && s.turn.is_none()
                && !s.waking
                && s.external.is_empty()
                && s.asks.is_empty()
        }) == Some(true)
    }

    /// Whether `text`'s task notifications are all of tasks a stop for a
    /// switch ended, told within [`crate::cli::switch::STOP_TASKS_MS`] of
    /// the stop: the stop's own notes. Each is the stop's once.
    pub fn stop_caused(&self, id: &str, text: &str) -> bool {
        let found = crate::cli::background::notifications(text);
        if found.is_empty() {
            return false;
        }
        let now = now_ms();
        self.with(id, |s| {
            s.stop_tasks.retain(|_, until| *until > now);
            let all = found.iter().all(|n| s.stop_tasks.contains_key(&n.task_id));
            if all {
                // Told: a later word of the same task is not the stop's.
                for n in &found {
                    s.stop_tasks.remove(&n.task_id);
                }
            }
            all
        }) == Some(true)
    }

    /// Opens a Chat turn for output Claude Code started by itself: a notice
    /// (not a message from the person) sent with `harness::send`, so the Chat
    /// shows the conversation working and its Stop reaches the session. The
    /// turn is not typed into Claude Code; it ends on Claude Code's
    /// turn_duration, as any other.
    pub async fn wake(self: &Arc<Self>, id: &str, reason: &str) {
        self.wake_for(id, reason, false).await;
    }

    /// [`Self::wake`] for output Claude Code writes by itself (a reply, a
    /// message it starts): during a switch whose stop typed into Claude
    /// Code, the stop caused it (the answer it ended, the sub-agents it
    /// told of), and no turn opens.
    pub async fn wake_on_output(self: &Arc<Self>, id: &str, reason: &str) {
        self.wake_for(id, reason, true).await;
    }

    async fn wake_for(self: &Arc<Self>, id: &str, reason: &str, output: bool) {
        if !self.needs_wake(id) {
            return;
        }
        // During a "Switch now" or a stop for a switch (`switch.rs`): kept,
        // every reason, and opened once it ends; only what the stop caused
        // is dropped.
        let kept = self.with(id, |s| {
            if s.switching == 0 {
                return None;
            }
            if output && s.stop_output {
                return Some(false);
            }
            if !s.wake_after_switch.iter().any(|r| r == reason) {
                s.wake_after_switch.push(reason.to_string());
            }
            Some(true)
        });
        match kept.flatten() {
            Some(true) => {
                tracing::info!(session = %id, %reason, "Claude Code woke during a Switch now: its turn opens once the switch ends");
                return;
            }
            Some(false) => {
                tracing::info!(session = %id, %reason, "Claude Code's output during a Switch now is what its stop caused; no turn");
                return;
            }
            None => {}
        }
        // What woke it may quote Claude Code's sign-in words (a background
        // task's end): they reach no one (`accounts.rs`).
        let reason = &*crate::cli::accounts::without_sign_in_words(reason);
        let key = format!("{WAKE_PREFIX}{}", uuid::Uuid::new_v4());
        self.with(id, |s| {
            s.waking = true;
            s.woke_for = Some(reason.to_string());
            s.ended_without_turn = false;
            s.external.push_back(key.clone());
        });
        tracing::info!(session = %id, %reason, "Claude Code answers without a prompt; opening a turn");
        let sent = self
            .call(
                "harness::send",
                json!({
                    "harness": NS,
                    "session_id": id,
                    "idempotency_key": key,
                    "message": {
                        "role": "custom", "custom_type": "notice",
                        "content": [{ "type": "text", "text": reason }],
                        "details": { "reason": "info", "message": reason },
                        "timestamp": now_ms(),
                    },
                }),
                30_000,
            )
            .await;
        match sent {
            // Queued behind a running turn: its own turn comes after that one.
            Ok(answer) if answer["queued"] == true => {}
            Ok(_) => {
                // The send waited for this worker to take the wake's turn: a
                // marker still here never got one (the harness refused it
                // before it ran), and would hold every later wake back.
                self.with(id, |s| {
                    if let Some(at) = s.external.iter().position(|k| k == &key) {
                        s.external.remove(at);
                        s.waking = false;
                        s.early_failure = None;
                    }
                });
            }
            Err(error) => {
                tracing::warn!(%error, "harness::send of a wake failed");
                self.with(id, |s| {
                    s.external.retain(|k| k != &key);
                    s.waking = false;
                    s.early_failure = None;
                });
            }
        }
    }

    // -----------------------------------------------------------------------
    // Slash commands and the screens they open

    /// Follows a slash command from the Chat. Claude Code answers it in the
    /// transcript (handled there) or runs it as a prompt (a turn like any
    /// other); a command that opens a screen in the terminal gets the screen
    /// copied into the Chat, and closed. One that shows nothing ends once the
    /// session sits idle, and so does one the worker did not press Enter for
    /// (`entered`): a screen that opens then is the person's at the terminal.
    /// A message that is no command is followed only then: when the transcript
    /// does not show it, the person cleared it, and the Chat says it is lost.
    fn watch_slash(self: &Arc<Self>, id: &str, turn_id: &str, entered: bool) {
        let (me, id, turn_id) = (self.clone(), id.to_string(), turn_id.to_string());
        tokio::spawn(async move {
            let started = now_ms();
            let mut idle = false;
            sleep_ms(1_200).await;
            loop {
                let open = me.with(&id, |s| {
                    let turn = s.turn.as_ref().filter(|t| t.id == turn_id)?;
                    let seen = turn.command_seen || !turn.slash && turn.prompt_seen;
                    (!seen).then_some(turn.slash)
                });
                let Some(slash) = open.flatten() else {
                    return;
                };
                let capture = me.pane(&id).map(|p| p.screen()).unwrap_or_default();
                // Claude Code's account question is answered (`owner.rs`),
                // not copied into the Chat and closed.
                if pane::account_question(&capture).is_some() {
                    sleep_ms(700).await;
                    continue;
                }
                if let Some(screen) = pane::screen_of(&capture).filter(|_| entered) {
                    me.with(&id, |s| {
                        if let Some(t) = &mut s.turn {
                            t.command_seen = true;
                        }
                        // Closing it writes "… dismissed" or "… cancelled" to the transcript.
                        s.quiet_until = now_ms() + 5_000;
                    });
                    tracing::info!(session = %id, "a command opened a screen; copying it into the Chat and closing it");
                    me.command_output(&id, &screen, true).await;
                    me.close_screen(&id).await;
                    if me.turn_is(&id, &turn_id) {
                        me.end_turn(&id, "completed", json!({}), false).await;
                    }
                    return;
                }
                // On two looks in a row: one may catch a dialog that just closed.
                let was_idle = std::mem::replace(&mut idle, pane::idle_screen(&capture));
                if now_ms() - started > SLASH_GRACE_MS && was_idle && idle {
                    if !slash {
                        me.notice(&id, crate::cli::steer::LOST).await;
                    }
                    me.end_turn_of(&id, Some(&turn_id), "completed", json!({}), false)
                        .await;
                    return;
                }
                sleep_ms(700).await;
            }
        });
    }

    /// Closes the screen in the session: Escape while one shows (twice on an
    /// empty prompt would open Rewind).
    async fn close_screen(&self, id: &str) {
        for _ in 0..3 {
            let Some(pane) = self.pane(id) else {
                return;
            };
            if pane::screen_of(&pane.screen()).is_none() {
                return;
            }
            let _ = pane.escape();
            sleep_ms(600).await;
        }
    }

    // -----------------------------------------------------------------------
    // Liveness, and turns picked up after a restart

    pub async fn liveness(self: &Arc<Self>) {
        let running: Vec<(String, Turn, bool, u64, Option<String>)> = {
            let w = self.world();
            w.sessions
                .values()
                .filter(|s| s.parent.is_none() && s.started)
                .filter_map(|s| {
                    s.turn.clone().map(|t| {
                        (
                            s.session_id.clone(),
                            t,
                            !s.asks.is_empty() || crate::cli::message::waits(s),
                            s.last_activity,
                            s.bg.clone(),
                        )
                    })
                })
                .collect()
        };
        for (id, turn, asking, last_activity, bg_id) in running {
            // One the start found over ends on its own (`end_left_turn`).
            if turn.left || now_ms() - turn.started_at < 5_000 {
                continue;
            }
            // A launch owns the session and its pane until it returns: the
            // session it stopped to restart is not listed meanwhile, and no
            // pane shows, which is not Claude Code exiting.
            if self.with(&id, |s| s.launching.try_lock().is_err()) == Some(true) {
                continue;
            }
            let pane = match self.pane(&id) {
                Some(pane) => pane,
                None => {
                    // The attach client left: the session ended, or only the client did.
                    let alive = match &bg_id {
                        Some(b) => match bg::find(&self.claude_config(&id), b).await {
                            Ok(row) => row.is_some(),
                            // Not known to have ended (a listing that timed
                            // out, say): asked again on the next pass.
                            Err(error) => {
                                tracing::debug!(%error, session = %id, "listing the background sessions failed");
                                continue;
                            }
                        },
                        // Followed where the person has it open.
                        None => match self.followed_in_terminal(&id) {
                            Some(said) => {
                                self.look_in_terminal(&id, &turn, last_activity, &said)
                                    .await;
                                continue;
                            }
                            None => false,
                        },
                    };
                    match (alive, &bg_id) {
                        (true, Some(b)) => match self.attach(&id, b).await {
                            Ok(pane) => pane,
                            Err(_) => continue,
                        },
                        _ => {
                            self.end_turn_of(&id, Some(&turn.id), "failed", json!({ "reason": "Claude Code exited.", "error_kind": "agent_exited" }), false).await;
                            continue;
                        }
                    }
                }
            };
            // A message goes into it next (`behind.rs`).
            if !turn.at_its_own()
                && self.with(&id, |s| !s.behind.is_empty() && s.steers.is_empty()) == Some(true)
            {
                continue;
            }
            if !turn.prompt_seen && !asking && self.prompt_held(&id, &turn, &pane).await {
                continue;
            }
            // A turn Claude Code ended without a turn_duration (a command, an error): the session sits idle.
            if !turn.prompt_seen || asking {
                continue;
            }
            if now_ms()
                - last_activity
                    .max(turn.started_at)
                    .max(pane.last_output_ms())
                < IDLE_END_MS
            {
                continue;
            }
            if !pane::idle_screen(&pane.screen()) {
                self.with(&id, |s| {
                    if let Some(t) = &mut s.turn {
                        t.idle_since = None;
                    }
                });
                continue;
            }
            // Idle on two checks in a row: a session that just closed a dialog has not written its transcript yet.
            if !self.idle_twice(&id, &turn.id) {
                continue;
            }
            tracing::info!(turn = %turn.id, "turn ended: the session sits idle at its prompt");
            // A message sent into the turn that Claude Code never showed.
            self.give_up_steers(&id, "the session sits idle").await;
            self.end_turn_of(&id, Some(&turn.id), "completed", json!({}), false)
                .await;
        }
    }

    /// Whether the session sat idle on the last look at its turn `turn_id`
    /// too; this look counts.
    pub(crate) fn idle_twice(&self, id: &str, turn_id: &str) -> bool {
        self.with(id, |s| look_idle(s.turn.as_mut(), turn_id, now_ms())) == Some(IdleLook::Again)
    }

    /// After a restart, the turns the harness still runs for this worker's
    /// conversations: picked up again so their end is reported (the worker
    /// keeps a turn in memory only), or ended now if Claude Code finished
    /// meanwhile.
    /// `harness::status` of a conversation, asked again every half second
    /// while the harness has not registered it, for at most `wait_ms` (shared
    /// by every conversation the start resumes).
    async fn harness_status(&self, id: &str, wait_ms: &mut u64) -> anyhow::Result<Value> {
        loop {
            match self
                .call("harness::status", json!({ "session_id": id }), 10_000)
                .await
            {
                Err(error)
                    if *wait_ms > 0 && format!("{error:#}").contains("function_not_found") =>
                {
                    sleep_ms(HARNESS_POLL_MS).await;
                    *wait_ms = wait_ms.saturating_sub(HARNESS_POLL_MS);
                }
                other => return other,
            }
        }
    }

    pub async fn resume_turns(self: &Arc<Self>) {
        let ids: Vec<(String, Option<String>)> = {
            let w = self.world();
            w.sessions
                .values()
                .filter(|s| s.parent.is_none() && s.turn.is_none())
                .map(|s| (s.session_id.clone(), s.bg.clone()))
                .collect()
        };
        // The engine starts this worker and the harness together, and the
        // harness can come second: its status is waited for, a while.
        let mut wait_ms = HARNESS_WAIT_MS;
        let any = !ids.is_empty();
        for (id, bg_id) in ids {
            // A terminal card withdrawn here leaves its dialog waiting.
            let stale = self.withdraw_stale_cards(&id).await;
            {
                let (me, id) = (self.clone(), id.clone());
                tokio::spawn(async move { me.withdraw_orphan_hook_cards(&id).await });
            }
            let status = match self.harness_status(&id, &mut wait_ms).await {
                Ok(status) => status,
                Err(error) => {
                    tracing::warn!(%error, session = %id, "harness::status failed");
                    continue;
                }
            };
            // Messages sent into a turn that the last run had not typed yet.
            self.give_up_untyped_steers(&id).await;
            // Before the turn is told to run: these open none.
            self.peers_resumed(&id).await;
            let stale = self.held_resumed(&id).await || stale;
            let Some(turn_id) = status["turn_id"]
                .as_str()
                .filter(|_| status["status"] == "running")
            else {
                // Their turn ended: Claude Code runs them now or never.
                self.with(&id, crate::cli::steer::turn_ended);
                // A card may wait on a hook that does not ask again, or a
                // dialog lost its terminal card above: the terminal card
                // needs the session's screen (`permit.rs`).
                // Messages that wait for its question attach it themselves
                // (`behind.rs`).
                if (stale || status["open_asks"].as_u64().unwrap_or(0) > 0)
                    && let Some(b) = &bg_id
                    && matches!(bg::find(&self.claude_config(&id), b).await, Ok(Some(_)))
                {
                    let _ = self.attach(&id, b).await;
                }
                continue;
            };
            let on_their_way = self
                .with(&id, |s| {
                    let mut t = Turn::new(turn_id, now_ms());
                    t.prompt_seen = true;
                    s.turn = Some(t);
                    !s.steers.is_empty() || !s.behind.is_empty()
                })
                .unwrap_or(false);
            let running = match &bg_id {
                Some(b) if self.with(&id, |s| !s.behind.is_empty()) == Some(true) => {
                    bg::runs_or_asks(&self.claude_config(&id), b).await
                }
                Some(b) => bg::find(&self.claude_config(&id), b)
                    .await
                    .map(|row| row.is_some()),
                None => Ok(self.followed_in_terminal(&id).is_some()),
            };
            match running {
                Ok(false) => {
                    self.give_up_steers(&id, "Claude Code exited").await;
                    self.end_left_turn(
                        &id,
                        turn_id,
                        "failed",
                        json!({ "reason": "Claude Code exited.", "error_kind": "agent_exited" }),
                    );
                }
                // Idle, unless a message sent into the turn is still to run:
                // Claude Code may be about to (the liveness pass ends the
                // turn, and says it lost, if it does not).
                _ if !on_their_way && self.idle_in_transcript(&id) => {
                    self.end_left_turn(&id, turn_id, "completed", json!({}));
                }
                Ok(true) => {
                    if let Some(b) = &bg_id {
                        let _ = self.attach(&id, b).await;
                    }
                    // Stopped under a held message's dialog: the last run was
                    // to end it. At its deadline for a Stop the harness does,
                    // and takes away the message's card, which waits still.
                    let stopped = self.with(&id, |s| {
                        let owed = s.stop_owed.as_ref();
                        owed.is_some_and(|owed| owed.turn.as_deref() == Some(turn_id))
                    });
                    if stopped == Some(true) {
                        self.end_turn(&id, "cancelled", json!({}), false).await;
                        continue;
                    }
                    tracing::info!(turn = %turn_id, session = %id, "turn resumed");
                }
                // Not known to have ended: the liveness pass asks again and
                // attaches, or ends the turn once the session is not listed.
                Err(error) => {
                    tracing::warn!(%error, turn = %turn_id, session = %id, "turn resumed; listing the background sessions failed");
                }
            }
        }
        if any {
            let me = self.clone();
            tokio::spawn(async move {
                me.close_left_relays(None).await;
                // One the last run was giving as it stopped.
                sleep_ms(LEFT_RELAYS_MS).await;
                me.close_left_relays(None).await;
            });
        }
    }

    /// Reports the end of a turn the harness runs and Claude Code does not,
    /// [`HAND_OVER_MS`] after the start and off its path. The turn may be a
    /// message sent as this worker started: the harness hands it over under
    /// the conversation's lock, the handler waits for the start, and a
    /// report, which needs that lock, would hold the start until the harness
    /// gave the message up. Handed over meanwhile (`on_turn` put a turn of
    /// its own there), it goes on; one the person stopped ends on the Stop.
    /// Handed over later still, it is refused ([`Sess::left_ended`]).
    fn end_left_turn(
        self: &Arc<Self>,
        id: &str,
        turn_id: &str,
        status: &'static str,
        extra: Value,
    ) {
        self.with(id, |s| {
            if let Some(t) = s.turn.as_mut().filter(|t| t.id == turn_id) {
                t.left = true;
            }
        });
        let (me, id, turn_id) = (self.clone(), id.to_string(), turn_id.to_string());
        tokio::spawn(async move {
            me.wait_resumed().await;
            sleep_ms(HAND_OVER_MS).await;
            me.end_turn_as(&id, Some(&turn_id), true, status, extra, false)
                .await;
        });
    }

    /// A Chat conversation was deleted: stop following it. A main
    /// conversation's background session ends and leaves the daemon's list
    /// (Claude Code keeps the transcript); a sub-agent's conversation only
    /// stops getting writes.
    pub async fn forget(self: &Arc<Self>, id: &str) {
        // For the guard on `claude rm`, before the conversation goes.
        let transcript = self.transcript_for_rm(id);
        let removed = {
            let mut w = self.world();
            let Some(mut s) = w.sessions.remove(id) else {
                return;
            };
            if let Some(agent) = &s.agent_id {
                w.by_agent.remove(agent);
            }
            if let Some(parent) = s.parent.clone() {
                if let Some(p) = w.sessions.get_mut(&parent) {
                    p.children.retain(|(_, c)| c != id);
                    // Claude Code keeps the sub-agent's files: not opened again.
                    p.deleted_children.extend(s.agent_id.clone());
                }
                None
            } else {
                for (agent, cid) in std::mem::take(&mut s.children) {
                    w.by_agent.remove(&agent);
                    w.sessions.remove(&cid);
                }
                for (_, mut pending) in std::mem::take(&mut s.asks) {
                    if let Some(tx) = pending.tx.take() {
                        let _ = tx.send(Some(crate::cli::sess::CardAnswer {
                            cancelled: true,
                            ..Default::default()
                        }));
                    }
                }
                let config = self.config.on(s.config_dir.as_deref());
                // One the person started, and the Chat only followed, stays.
                let running = s.bg.as_ref().filter(|_| !s.outside).map(|bg| Left {
                    folder: config.config_dir.clone(),
                    bg: bg.clone(),
                });
                let left = s.left.drain(..).chain(running.clone()).collect();
                w.leave(id, s.delegated, left);
                Some((running, config, s.cwd.clone(), s.launching.clone()))
            }
        };
        self.save_state();
        match removed {
            None => {
                tracing::info!(session = %id, "sub-agent conversation deleted; no longer followed")
            }
            Some((running, config, cwd, launching)) => {
                self.set_pane(id, None);
                if let Some(session) = running {
                    let b = &session.bg;
                    let _ = bg::stop(&config, b).await;
                    // Its worktree, if it entered one, stays (`bg::rm_safely`).
                    let forgot = match &transcript {
                        Ok(transcript) => {
                            bg::rm_safely(&config, b, &cwd, None, transcript.as_deref()).await
                        }
                        Err(why) => Ok(bg::Forgot::Kept(why.clone())),
                    };
                    match forgot {
                        Ok(bg::Forgot::Kept(why)) => {
                            tracing::warn!(session = %id, bg = %b, %why, "the deleted conversation's background session is left in the daemon's list (remove it by hand with claude rm)");
                        }
                        Ok(bg::Forgot::NotListed) => {
                            tracing::warn!(session = %id, bg = %b, "the deleted conversation's background session is not listed as ended: it is left as it is");
                        }
                        Ok(bg::Forgot::Removed) => {
                            self.no_longer_left_once_started(id, vec![session], launching)
                        }
                        Err(error) => {
                            tracing::warn!(session = %id, bg = %b, %error, "forgetting the deleted conversation's background session failed");
                        }
                    }
                } else {
                    self.no_longer_left_once_started(id, Vec::new(), launching);
                }
                tracing::info!(session = %id, "conversation deleted; its background session ended");
            }
        }
    }
}

/// `work`, or `None` as soon as `over`, which is asked before each of its steps:
/// what comes after a Stop is not handled, and what it had begun is dropped.
pub(crate) async fn unless<T>(
    over: impl Fn() -> bool,
    work: impl std::future::Future<Output = T>,
) -> Option<T> {
    tokio::pin!(work);
    let mut look = tokio::time::interval(Duration::from_millis(100));
    std::future::poll_fn(|cx| {
        if over() {
            return Poll::Ready(None);
        }
        while look.poll_tick(cx).is_ready() {}
        work.as_mut().poll(cx).map(Some)
    })
    .await
}

// Before typing, and while a turn's prompt has not shown.
impl Worker {
    /// For a turn whose prompt Claude Code has not shown yet: answers the
    /// account question that holds it, or fails the turn when it is not the
    /// worker's to answer (`owner.rs`); follows a copy whose id the daemon
    /// lists; and ends the turn when
    /// the background session no longer runs while its terminal client
    /// stays (a client that left the session for the agents list never says
    /// the session ended). Asked of the daemon at most every
    /// [`ALIVE_CHECK_MS`], once the turn is [`HELD_PROMPT_MS`] old. Answers
    /// whether the pass is done with this turn.
    async fn prompt_held(self: &Arc<Self>, id: &str, turn: &Turn, pane: &Arc<Pane>) -> bool {
        let now = now_ms();
        if pane::account_question(&pane.screen()).is_some() {
            self.on_held_question(id, &turn.id, pane).await;
            return true;
        }
        if now.saturating_sub(turn.started_at) < HELD_PROMPT_MS {
            return false;
        }
        let due = self.with(id, |s| {
            let due = now.saturating_sub(s.alive_checked_at) >= ALIVE_CHECK_MS;
            if due {
                s.alive_checked_at = now;
            }
            due
        });
        if due != Some(true) {
            return false;
        }
        match bg::find(&self.claude_config(id), &pane.id).await {
            Ok(None) => {
                tracing::info!(session = %id, bg = %pane.id, "the background session ended while its terminal client stayed");
                pane.close();
                self.set_pane(id, None);
                self.end_turn_of(
                    id,
                    Some(&turn.id),
                    "failed",
                    json!({ "reason": "Claude Code exited.", "error_kind": "agent_exited" }),
                    false,
                )
                .await;
                true
            }
            Ok(Some(row)) => {
                // A copy whose id no hook or request named yet.
                if self.with(id, |s| s.copy_pending) == Some(true)
                    && let Some(new) = row.session_id.as_deref()
                    && self.adopt_copy(id, new)
                {
                    tracing::info!(session = %id, claude = %new, "the copy's Claude session id, listed by the daemon");
                }
                false
            }
            Err(error) => {
                tracing::debug!(%error, session = %id, "listing the background sessions failed");
                false
            }
        }
    }

    /// Waits until Claude Code shows its prompt in `pane`, with no dialog
    /// over it, and reads its input ([`Pane::reads_input`]; a prompt that
    /// stays with the input off counts after [`INPUT_WAIT_MS`]). A prompt
    /// pasted before could land in whatever the terminal shows (a dialog, a
    /// screen still loading), and the turn would wait for a prompt that never
    /// reached the transcript; a dialog's Enter would choose in it (the
    /// account question's first option is "Exit Claude Code"). The account
    /// question of a session moved to its account's folder is answered
    /// (`owner.rs`), and so is Claude Code's Bypass Permissions warning when
    /// the person asked for no prompts (`expect.asked`, `skip.rs`), at most
    /// [`crate::cli::skip::ACCEPTS`] times; any other dialog that stays
    /// fails the turn, saying what it asks.
    pub(crate) async fn wait_ready(
        self: &Arc<Self>,
        id: &str,
        pane: &Pane,
        expect: crate::cli::skip::Expect,
        turn: Option<&str>,
    ) -> Result<(), EnsureError> {
        // Meanwhile a dialog that stays gets its terminal card (`permit.rs`).
        let _waiting = ReadyWait::new(self, id);
        let mut until = now_ms() + READY_TIMEOUT_MS;
        let mut accepted = 0;
        // Since when the prompt shows with the input still off.
        let mut deaf_since = None;
        loop {
            // Its message waits behind a card now (`behind.rs`).
            if self.with(id, |s| {
                s.turn
                    .as_ref()
                    .is_some_and(|t| t.behind && Some(t.id.as_str()) == turn)
            }) == Some(true)
            {
                return Err(EnsureError::Behind);
            }
            // Stopped, ended (a card opened) or replaced.
            if turn.is_some_and(|t| !self.turn_runs(id, t)) {
                return Err(EnsureError::Stopped);
            }
            if !pane.alive() {
                // What Claude Code said as it left: its refusal of the flag
                // (as root, say) is the turn's reason, when the turn wanted
                // the flag.
                let last = crate::cli::skip::last_lines(&pane.screen());
                if expect.flag && crate::cli::skip::refused_text(&last) {
                    return Err(crate::cli::skip::refusal_error(
                        &last,
                        expect.asked,
                        &self.config.claude_args,
                    ));
                }
                return Err(EnsureError::Failed(
                    "the background session ended before it showed its prompt".into(),
                ));
            }
            // Before the screen: what is drawn after the input came on counts.
            let reads_input = pane.reads_input();
            let screen = pane.screen();
            if expect.asked && crate::cli::skip::bypass_warning(&screen).is_some() {
                if accepted >= crate::cli::skip::ACCEPTS {
                    return Err(EnsureError::Refused(format!(
                        "Claude Code kept showing its Bypass Permissions warning after \"Yes, I accept\" was chosen {accepted} times for you, so the message was not typed. Send it again, or turn off Skip permission prompts."
                    )));
                }
                accepted += 1;
                tracing::info!(session = %id, accepted, "Claude Code shows its Bypass Permissions warning; accepting it, as the person asked for no permission prompts");
                if let Err(error) = crate::cli::owner::choose(
                    pane,
                    "Yes, I accept",
                    |o| o.starts_with("Yes, I accept"),
                    crate::cli::owner::DOWN,
                    |s| crate::cli::skip::bypass_warning(s).is_some(),
                )
                .await
                {
                    return Err(EnsureError::Refused(format!(
                        "Claude Code's Bypass Permissions warning could not be accepted in its terminal ({error})."
                    )));
                }
                let drawn = now_ms() + crate::cli::owner::DRAW_MS;
                while now_ms() < drawn && crate::cli::skip::bypass_warning(&pane.screen()).is_some()
                {
                    sleep_ms(100).await;
                }
                until = until.max(now_ms() + READY_TIMEOUT_MS);
                continue;
            }
            if pane::account_question(&screen).is_some() {
                match self.settle_account_question(id, pane, turn).await {
                    Ok(true) => {
                        until = until.max(now_ms() + READY_TIMEOUT_MS);
                        continue;
                    }
                    Ok(false) => {}
                    Err(reason) => return Err(EnsureError::Failed(reason)),
                }
            }
            let dialog = pane::open_dialog(&screen);
            if dialog.is_none() && pane::shows_prompt(&screen) {
                let since = *deaf_since.get_or_insert_with(now_ms);
                if reads_input {
                    return Ok(());
                }
                if now_ms().saturating_sub(since) >= INPUT_WAIT_MS {
                    tracing::warn!(session = %id, waited_ms = INPUT_WAIT_MS, "Claude Code shows its prompt but never turned bracketed paste on: the message is typed all the same, and may stay unsent in the input line");
                    return Ok(());
                }
                sleep_ms(50).await;
                continue;
            }
            deaf_since = None;
            if dialog.is_some() {
                self.with(id, |s| {
                    if let Some(t) = s.turn.as_mut().filter(|t| Some(t.id.as_str()) == turn) {
                        t.dialog = true;
                    }
                });
            }
            if now_ms() >= until {
                return Err(EnsureError::Failed(match dialog {
                    Some(text) => {
                        self.need_opened(
                            id,
                            &format!("message_{}", crate::cli::util::random_hex(6)),
                            "message_not_typed",
                            &text,
                            Vec::new(),
                        );
                        let attach = attach_command(
                            self.claude_config(id).config_dir_env.as_deref(),
                            &pane.id,
                        );
                        format!(
                            "Claude Code shows a question the Chat cannot answer, so the message was not typed into it: \"{}\". Answer it in its terminal ({attach}), then send the message again.",
                            one_line(&text)
                        )
                    }
                    None => format!(
                        "Claude Code did not show its prompt within {} s",
                        READY_TIMEOUT_MS / 1000
                    ),
                }));
            }
            sleep_ms(300).await;
        }
    }
}

/// Whether a turn's end quotes Claude Code's own sign-in phrasing in its
/// reason (`accounts::says_claude_codes_sign_in`).
fn quotes_sign_in(extra: &Value) -> bool {
    ["reason", "result_error"].iter().any(|key| {
        extra[*key]
            .as_str()
            .is_some_and(crate::cli::accounts::says_claude_codes_sign_in)
    })
}

/// A turn that runs again after a sign-in error (`Worker::run_again`):
/// what it types (the message Claude Code never got, or `continue`), and
/// the account whose sign-in it runs on.
struct RunAgain {
    id: String,
    turn_id: String,
    message: Value,
    entry: Option<String>,
    want: Want,
    label: String,
    home: Option<PathBuf>,
}

/// What the end of a turn that failed on Claude Code's sign-in writes,
/// once tmux answered (`Worker::run_again_after_sign_in`).
enum Commit {
    /// A new turn replaced it: nothing written.
    Gone,
    /// It is being stopped: it ends cancelled.
    Stopped,
    /// It ends on its failure, written.
    End,
    /// It runs again: its prompt reset, typing this.
    Again {
        message: Value,
        entry: Option<String>,
        want: Want,
    },
}

/// What the end of a turn found about Claude Code's sign-in
/// (`Worker::run_again_after_sign_in`).
enum Recovery {
    /// No sign-in error the turn runs again for: it ends as it is.
    NotMine,
    /// The turn runs again: nothing ends now.
    Running,
    /// A new turn replaced it meanwhile, and reported it: nothing ends.
    Gone,
    /// The turn `turn_id` ends: failed, with words that say where to sign
    /// the account in (its failure), or cancelled, stopped meanwhile.
    End { turn_id: String, cancelled: bool },
}

const OTHER_SESSION: &str = "Claude Code would start another session in its own window, which this chat doesn't follow, so nothing was sent. Send /clear on its own to start a fresh session here; it needs a harness worker that has it.";

/// A message that Claude Code answers with another session in its window.
#[derive(Debug, PartialEq)]
enum OtherSession {
    /// Its command and nothing else.
    Command,
    /// More words: the person wrote a sentence. This is how it goes in, its
    /// first word in quotes: Claude Code runs a command behind a space or a
    /// line break too (tried with 2.1.357).
    Sentence(String),
}

/// `/clear` and its other names. The harness keeps a bare `/clear` to itself
/// ([`crate::cli::release`]); an older one hands it over.
fn other_session(text: &str) -> Option<OtherSession> {
    let (name, rest) = text.split_at(text.find(char::is_whitespace).unwrap_or(text.len()));
    let known = ["/clear", "/reset", "/new"]
        .iter()
        .any(|known| name.eq_ignore_ascii_case(known));
    known.then(|| match rest.trim().is_empty() {
        true => OtherSession::Command,
        false => OtherSession::Sentence(format!("\"{name}\"{rest}")),
    })
}

/// Whether `failure` is one the proxy saw (a usage limit, an account with no
/// token): what a turn ends on rather than Claude Code's own error.
fn proxy_failure(failure: Option<&crate::cli::accounts::Failure>) -> bool {
    matches!(
        failure,
        Some(
            crate::cli::accounts::Failure::Limit { .. }
                | crate::cli::accounts::Failure::Account { .. }
        )
    )
}

/// How long a turn that runs again after a sign-in error waits for Claude
/// Code's daemon to list the session idle before it restarts it.
pub(crate) const SIGN_IN_IDLE_MS: u64 = if cfg!(test) { 1_000 } else { 10_000 };

/// The notice a turn leaves when the restart it wants (another model,
/// effort, account folder or skip setting) waits for Claude Code to be idle.
pub const RESTART_HELD: &str =
    "Claude Code is still working in the background; the new settings apply when it finishes.";

/// The end of a turn Claude Code cannot run without permission prompts for
/// (`skip.rs`): failed, with the code the Chat reads.
fn skip_refused(reason: &str) -> Value {
    json!({
        "reason": reason,
        "failure": { "code": crate::cli::skip::REFUSED_CODE, "retryable": false },
    })
}

/// Why the turn fails in a folder the person trusted on the card and Claude
/// Code still does not: Claude Code's own words, which say what to do
/// (`said`), what came of trusting it for the person (`trusting`), and how to
/// open the account's folder the words leave out (`env_dir`).
fn still_not_trusted(
    said: &str,
    trusting: &anyhow::Result<Trusting>,
    env_dir: Option<&Path>,
) -> String {
    let mut why = format!(
        "Claude Code still does not trust the folder, so it did not get the message. It says: \"{}\"",
        one_line(said)
    );
    if let Some(dir) = env_dir {
        why.push_str(&format!(
            " For this account, `claude` there is `env CLAUDE_CONFIG_DIR={} claude`.",
            crate::cli::folder::shell_word(&dir.to_string_lossy())
        ));
    }
    match trusting {
        Ok(Trusting::Unanswered(screen)) if screen.is_empty() => {
            why.push_str(" Opened there to trust it, it showed nothing.");
        }
        Ok(Trusting::Unanswered(screen)) => why.push_str(&format!(
            " Opened there to trust it, it showed: \"{}\"",
            one_line(screen)
        )),
        Err(error) => why.push_str(&format!(" Opening it there to trust it failed: {error:#}.")),
        Ok(Trusting::Answered | Trusting::NotAsked) => {}
    }
    why
}

/// A dialog's text on one line, for a turn's failure.
fn one_line(text: &str) -> String {
    let joined = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    if joined.chars().count() > 300 {
        format!("{}…", joined.chars().take(299).collect::<String>())
    } else {
        joined
    }
}

/// A card's answer as the card helpers read it.
pub fn card_answer_json(a: &crate::cli::sess::CardAnswer) -> Value {
    json!({ "answers": a.answers, "answer_text": a.answer_text, "dismissed": a.dismissed })
}

/// The transcript entry the harness writes for the message a marker in
/// `Sess::external` sent, which its turn names as `user_entry_id`: a send's
/// message is `e_idem_<idempotency key>`, escaped as the harness escapes it.
/// A wake's marker is its key; a prompt typed in the terminal is marked by
/// its transcript uuid and sent as `cc_<uuid>` (`mirror.rs`).
pub(crate) fn marker_entry_id(marker: &str) -> String {
    let key = if marker.starts_with(WAKE_PREFIX) {
        marker.to_string()
    } else {
        format!("cc_{marker}")
    };
    let mut id = String::from("e_idem_");
    for byte in key.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-') {
            id.push(char::from(byte));
        } else {
            id.push_str(&format!("~{byte:02X}"));
        }
    }
    id
}

/// The pause before the `attempt`th resend of a turn's end: growing, then
/// capped, so an outage costs one call a while.
fn report_delay(attempt: usize) -> u64 {
    REPORT_RETRY_MS[attempt.min(REPORT_RETRY_MS.len() - 1)]
}

/// Whether a turn's end the harness has not acknowledged is moot, given the
/// conversation's running turn in this worker (`None`: the conversation is
/// gone): a later turn reached the worker, which the harness dispatches only
/// once this one no longer runs there.
fn report_moot(running: Option<Option<String>>, turn_id: &str) -> bool {
    match running {
        None => true,
        Some(running) => running.is_some_and(|t| t != turn_id),
    }
}

/// The `harness::turn::report` that ends `turn` with `status`, and `extra`
/// (its reason, its failure).
pub(crate) fn end_report(id: &str, turn: &Turn, status: &str, extra: Value) -> Value {
    let mut payload =
        json!({ "session_id": id, "turn_id": turn.id, "kind": "completed", "status": status });
    if let Value::Object(extra) = extra {
        for (k, v) in extra {
            payload[k] = v;
        }
    }
    if matches!(status, "failed" | "cancelled") && turn.untyped && !turn.borrowed {
        // Ended before Claude Code got the message: the harness's retry, or its
        // resume after a stop, hands it over again, even after this worker restarts.
        payload["undelivered"] = json!(true);
    }
    payload
}

/// Keeps a turn's `said`, or a steer's, for the hook of the next prompt: typed
/// with the message, Claude Code would show its model the whole as text that
/// the person pasted. Whether there was any.
pub(crate) fn keep_said(s: &mut Sess, payload: &Value) -> bool {
    let Some(said) = payload["said"].as_str().filter(|said| !said.is_empty()) else {
        return false;
    };
    let kept = s.said.get_or_insert_default();
    if !kept.is_empty() {
        kept.push('\n');
    }
    kept.push_str(said);
    true
}

/// What a turn types (or answers a card with), and whether that is the
/// person's message, not typed yet (a failure before it is reports it
/// undelivered). `harness::retry` re-runs a failed turn without a new
/// message: Claude Code goes on from its own transcript, unless the failed
/// turn's message never reached it (H23), which is then typed. A message
/// stays `unsent` until it is typed; a prompt typed in the terminal reached
/// Claude Code after it. `typed_entry`: the entry of the last message typed.
fn turn_message(
    payload: &Value,
    plan: &Plan,
    unsent: &mut Option<Value>,
    typed_entry: Option<&str>,
) -> (Value, bool) {
    let retry = payload["retry"] == true;
    let entry = payload["user_entry_id"].as_str().filter(|e| !e.is_empty());
    match plan {
        Plan::Run if retry => {
            if let Some(message) = unsent {
                return (message.clone(), true);
            }
        }
        // Handed over again although Claude Code got it (the harness's start
        // call timed out after this worker typed it): it continues from its
        // transcript, where the message already is, instead of reading it twice.
        Plan::Run if entry.is_some() && entry == typed_entry => {
            return (retry_message(), false);
        }
        Plan::Run => {
            *unsent = Some(payload["message"].clone());
            return (payload["message"].clone(), true);
        }
        Plan::Follow { wake: false, .. } => *unsent = None,
        _ => {}
    }
    if retry {
        (retry_message(), false)
    } else {
        (payload["message"].clone(), false)
    }
}

/// Whether the turn's message waited for a dialog, or behind a card.
fn waited_for_dialog(s: &mut Sess) -> bool {
    let turn = s.turn.as_ref();
    turn.is_some_and(|t| t.dialog || t.waited.is_some())
}

pub(crate) fn retry_message() -> Value {
    user_message(RETRY_PROMPT)
}

pub(crate) fn user_message(text: &str) -> Value {
    json!({ "role": "user", "content": [{ "type": "text", "text": text }] })
}

/// One look at the session sitting idle, for the turn `expected`.
#[derive(Debug, PartialEq)]
enum IdleLook {
    /// Another turn runs now (or none): this look is not about it.
    Replaced,
    /// The first idle look: one more is waited for.
    First,
    /// Idle on the look before too.
    Again,
}

fn look_idle(turn: Option<&mut Turn>, expected: &str, now: u64) -> IdleLook {
    match turn {
        Some(t) if t.id == expected => match t.idle_since {
            Some(_) => IdleLook::Again,
            None => {
                t.idle_since = Some(now);
                IdleLook::First
            }
        },
        _ => IdleLook::Replaced,
    }
}

#[allow(dead_code)]
fn _durations() -> Duration {
    Duration::from_millis(SLASH_GRACE_MS)
}

/// Marks a launch that only waits for Claude Code's prompt (`wait_ready`):
/// the terminal card may open then, though the launch holds its lock.
struct ReadyWait {
    worker: Arc<Worker>,
    id: String,
}

impl ReadyWait {
    fn new(worker: &Arc<Worker>, id: &str) -> Self {
        worker.with(id, |s| s.ready_wait = true);
        Self {
            worker: worker.clone(),
            id: id.to_string(),
        }
    }
}

impl Drop for ReadyWait {
    fn drop(&mut self) {
        self.worker.with(&self.id, |s| s.ready_wait = false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::config::HarnessFile;

    const URL: Option<&str> = Some("ws://127.0.0.1:49134");

    fn noted(flags: &[&str], engine_url: Option<&str>) -> Vec<String> {
        let note = engine_url.map(|_| III_NOTE).unwrap_or_default();
        with_prompt(flags.iter().map(|f| f.to_string()).collect(), note)
    }

    #[test]
    fn the_iii_note_is_added_to_the_system_prompt() {
        assert_eq!(
            noted(&["--verbose"], URL),
            ["--verbose", "--append-system-prompt", III_NOTE]
        );
        assert_eq!(noted(&["--verbose"], None), ["--verbose"]);
    }

    // Prevents: the file rule read as one of the things to use only for iii.
    #[test]
    fn the_iii_note_ends_with_the_file_rule_for_every_reply() {
        let (iii, files) = III_NOTE.rsplit_once('\n').unwrap();
        assert!(iii.ends_with("needs one of its functions."), "{iii}");
        assert!(files.starts_with("In every reply, "), "{files}");
        // The form the console opens (`parseMarkdownFileLink`).
        assert!(files.contains("[retry.ts:47](/abs/path/retry.ts:47)"));
    }

    // Prevents: a chat named by an id the person cannot read or open.
    #[test]
    fn the_iii_note_says_how_to_link_a_chat() {
        assert!(
            III_NOTE
                .contains(r#"@session(id="<its iii session id>"), never by a bare or guessed id"#)
        );
    }

    // Prevents: a session that describes screens in the chat, or draws them as
    // if it were the person, with the notes going nowhere.
    #[test]
    fn the_iii_note_says_how_to_work_with_a_canvas() {
        let bullet = III_NOTE
            .lines()
            .find(|line| line.contains("`canvas::` functions exist"))
            .unwrap();
        assert!(bullet.starts_with("- When the "), "{bullet}");
        for said in [
            "a design, a prototype, a mockup or a new UI, or speak of a canvas",
            "`iii call directory::skills::get id=canvas`, then `id=canvas/craft`",
            "with no guide there, `iii call engine::functions::list prefix=canvas::`",
            "`canvas::notes::read` takes the person's notes: never call it for a look",
            "Give your `session_id`, written out, in every `canvas::` call",
            "without it the call counts as the person's, and their notes don't reach you",
        ] {
            assert!(bullet.contains(said), "{said} is missing from {bullet}");
        }
    }

    // Prevents: two agents that cannot reach each other and ask the person to
    // carry their words.
    #[test]
    fn the_iii_note_says_how_to_write_to_another_agent() {
        assert!(III_NOTE.contains(r#"iii call harness::tell --json '{"to": "#));
        assert!(III_NOTE.contains("iii call harness::peers` lists"));
    }

    // Prevents: the flag passed twice, which loses the person's text or the note.
    #[test]
    fn the_iii_note_follows_the_persons_own_system_prompt_text() {
        assert_eq!(
            noted(&["--append-system-prompt", "Be brief.", "--verbose"], URL),
            [
                "--append-system-prompt",
                &format!("Be brief.\n\n{III_NOTE}"),
                "--verbose"
            ]
        );
        assert_eq!(
            noted(&["--append-system-prompt=Be brief.", "--verbose"], URL),
            [
                &format!("--append-system-prompt=Be brief.\n\n{III_NOTE}"),
                "--verbose"
            ]
        );
        let own = ["--append-system-prompt", "Be brief."];
        assert_eq!(noted(&own, None), own);
    }

    #[test]
    fn the_iii_note_stays_out_beside_a_system_prompt_file() {
        for own in [
            &["--append-system-prompt-file", "/p.md"][..],
            &["--append-system-prompt-file=/p.md"][..],
        ] {
            assert_eq!(noted(own, URL), own);
        }
    }

    #[test]
    fn iii_is_looked_up_on_the_path_as_an_executable_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let path = format!("/nowhere:{}", bin.display());
        assert!(!iii_on_path(&path, dir.path()));
        let iii = bin.join("iii");
        std::fs::write(&iii, "").unwrap();
        std::fs::set_permissions(&iii, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!iii_on_path(&path, dir.path()));
        std::fs::set_permissions(&iii, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(iii_on_path(&path, dir.path()));
        assert!(iii_on_path("bin", dir.path()));
    }

    // Prevents: a message sent as the worker starts failing after 10 s. The
    // start took its turn for one the last run left, and its report waited
    // for the harness, which waited for the start.
    #[tokio::test]
    async fn a_message_sent_as_the_worker_starts_is_not_a_turn_left_behind() {
        use crate::cli::worker::tests_support::{calls, record_calls, reply, worker};
        for (handed_over, stopped) in [(true, false), (false, false), (false, true)] {
            let dir = tempfile::tempdir().unwrap();
            let w = worker(dir.path());
            w.world()
                .sessions
                .insert("c1".into(), crate::cli::sess::Sess::new("c1", "/w"));
            record_calls(&w);
            reply(
                &w,
                "harness::status",
                |_| json!({ "status": "running", "turn_id": "t1" }),
            );
            // The harness takes no report while it hands the message over.
            reply(
                &w,
                "harness::turn::report",
                |_| json!({ "ok": true, "__wait_ms": 10_000 }),
            );
            tokio::time::timeout(std::time::Duration::from_secs(5), w.resume_turns())
                .await
                .expect("the start waits for no report");
            w.mark_resumed();
            if handed_over {
                w.with("c1", |s| s.turn = Some(Turn::new("t1", now_ms())));
            }
            w.with("c1", |s| s.turn.as_mut().unwrap().stopping = stopped);
            sleep_ms(HAND_OVER_MS + 700).await;
            let exited = calls(&w)
                .iter()
                .filter(|(f, p)| {
                    f == "harness::turn::report"
                        && p["turn_id"] == "t1"
                        && p["reason"] == "Claude Code exited."
                })
                .count();
            let ends = !handed_over && !stopped;
            assert_eq!(exited, usize::from(ends));
            assert_eq!(w.with("c1", |s| s.turn.is_some()), Some(!ends));
            if ends {
                // Handed over only now: the harness ends it on that report.
                let late = json!({ "session_id": "c1", "turn_id": "t1", "message": "hello", "user_entry_id": "e1" });
                assert_eq!(w.on_turn(late).await, json!({ "accepted": false }));
                assert_eq!(w.with("c1", |s| s.turn.is_some()), Some(false));
            }
            w.stop();
        }
    }

    // `Worker::new` starts tasks on the runtime.
    #[tokio::test]
    async fn a_session_starts_with_the_iii_note_when_it_has_the_address_and_the_tool() {
        use std::os::unix::fs::PermissionsExt;
        const TEST: &str = "cli::turns::tests::a_session_starts_with_the_iii_note_when_it_has_the_address_and_the_tool";
        const TOOL: &str = "III_NOTE_TEST_TOOL";
        let root = tempfile::tempdir().unwrap();
        // The PATH comes from the process: each case runs this test again in
        // a child process with a PATH (and a HOME, for ~/.local/bin) of its own.
        let Ok(tool) = std::env::var(TOOL) else {
            let iii = root.path().join("iii");
            std::fs::write(&iii, "").unwrap();
            std::fs::set_permissions(&iii, std::fs::Permissions::from_mode(0o755)).unwrap();
            for (path, tool) in [
                (root.path().to_path_buf(), "yes"),
                (root.path().join("none"), "no"),
            ] {
                let out = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", TEST])
                    .env("PATH", path)
                    .env("HOME", root.path())
                    .env(TOOL, tool)
                    .output()
                    .unwrap();
                let out = String::from_utf8_lossy(&out.stdout);
                // A wrong TEST would run nothing and still exit 0.
                assert!(out.contains("1 passed"), "iii on the PATH: {tool}\n{out}");
            }
            return;
        };
        for engine_url in [None, URL] {
            let mut config = Config::from_file(&HarnessFile::default()).unwrap().unwrap();
            config.state_dir = root.path().join("state");
            config.engine_url = engine_url.map(str::to_string);
            let w = Worker::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9"), config);
            for delegated in [false, true] {
                let id = format!("c-{delegated}");
                let mut sess = crate::cli::sess::Sess::new(&id, "/w");
                sess.delegated = delegated;
                w.world().sessions.insert(id.clone(), sess);
                let flags = w.launch_flags(&id, &w.config, root.path(), None, None, false);
                assert_eq!(flags[0], "--settings");
                assert_eq!(
                    flags.iter().any(|f| f == III_NOTE),
                    engine_url.is_some() && tool == "yes"
                );
            }
        }
    }

    // Prevents: a retry that types "continue" after a turn failed before
    // Claude Code got the person's message (no proxy for a pinned account,
    // Claude Code that did not start).
    #[test]
    fn a_turn_that_ended_before_typing_its_message_reports_it_undelivered() {
        let mut turn = Turn::new("t1", 1);
        turn.untyped = true;
        let failed = end_report("s1", &turn, "failed", json!({ "reason": "no proxy" }));
        assert_eq!(failed["undelivered"], true);
        assert_eq!(failed["reason"], "no proxy");
        let cancelled = end_report("s1", &turn, "cancelled", json!({}));
        assert_eq!(cancelled["undelivered"], true);
        let completed = end_report("s1", &turn, "completed", json!({}));
        assert!(completed.get("undelivered").is_none());
        turn.untyped = false;
        let typed = end_report("s1", &turn, "failed", json!({}));
        assert!(typed.get("undelivered").is_none());
        assert_eq!(
            typed,
            json!({ "session_id": "s1", "turn_id": "t1", "kind": "completed", "status": "failed" })
        );
    }

    #[test]
    fn a_marker_names_the_entry_of_its_own_send() {
        let wake = "cc_wake_0b1c-9f";
        assert_eq!(marker_entry_id(wake), "e_idem_cc_wake_0b1c-9f");
        assert_eq!(
            marker_entry_id("5d2e8a40-77c1-4e0b-9a51-0e7c3f1a2b3c"),
            "e_idem_cc_5d2e8a40-77c1-4e0b-9a51-0e7c3f1a2b3c"
        );
        // Escaped as the harness escapes an idempotency key.
        assert_eq!(marker_entry_id("a/b"), "e_idem_cc_a~2Fb");
    }

    fn text(message: &Value) -> &str {
        message["content"][0]["text"].as_str().unwrap_or_default()
    }

    #[test]
    fn a_retry_types_the_message_that_never_reached_claude_code() {
        let message =
            json!({ "role": "user", "content": [{ "type": "text", "text": "fix the test" }] });
        let mut unsent = None;
        let sent = turn_message(
            &json!({ "message": message }),
            &Plan::Run,
            &mut unsent,
            None,
        );
        assert_eq!(sent, (message.clone(), true));
        assert_eq!(unsent.as_ref(), Some(&message));
        // Failed before it was typed: the retry types it, and keeps it until it is.
        let retry = json!({ "retry": true });
        assert_eq!(
            turn_message(&retry, &Plan::Run, &mut unsent, None),
            (message.clone(), true)
        );
        assert_eq!(unsent.as_ref(), Some(&message));
        // Typed (the worker clears it then): the retry continues.
        unsent = None;
        let (cont, delivers) = turn_message(&retry, &Plan::Run, &mut unsent, None);
        assert_eq!((text(&cont), delivers), (RETRY_PROMPT, false));
        // A prompt typed in the terminal reached Claude Code after the unsent one.
        unsent = Some(message.clone());
        let typed = Plan::Follow {
            wake: false,
            ended: false,
        };
        turn_message(&json!({ "message": "ls" }), &typed, &mut unsent, None);
        assert_eq!(unsent, None);
        // A card's answer leaves it (the trust card's answer types it next).
        unsent = Some(message.clone());
        let (_, delivers) = turn_message(
            &json!({ "message": "Yes" }),
            &Plan::Answer,
            &mut unsent,
            None,
        );
        assert!(!delivers);
        assert_eq!(unsent.as_ref(), Some(&message));
        let (cont, _) = turn_message(&retry, &Plan::Answer, &mut unsent, None);
        assert_eq!(text(&cont), RETRY_PROMPT);
    }

    // Prevents: the person's message typed twice when the harness's start
    // call timed out after this worker typed it, and its retry handed the
    // same entry over again.
    #[test]
    fn a_message_claude_code_already_got_is_not_typed_again() {
        let message = json!({ "role": "user", "content": [{ "type": "text", "text": "ship it" }] });
        let again = json!({ "message": message, "user_entry_id": "e_1" });
        let mut unsent = None;
        let (cont, delivers) = turn_message(&again, &Plan::Run, &mut unsent, Some("e_1"));
        assert_eq!((text(&cont), delivers), (RETRY_PROMPT, false));
        assert_eq!(unsent, None);
        // An entry never typed is handed over as usual (H23).
        assert_eq!(
            turn_message(&again, &Plan::Run, &mut unsent, Some("e_0")),
            (message.clone(), true)
        );
        assert_eq!(unsent.as_ref(), Some(&message));
        unsent = None;
        assert_eq!(
            turn_message(&again, &Plan::Run, &mut unsent, None),
            (message.clone(), true)
        );
        // No entry id to compare: typed.
        let bare = json!({ "message": message, "user_entry_id": "" });
        assert_eq!(
            turn_message(&bare, &Plan::Run, &mut None, Some("")),
            (message, true)
        );
    }

    // Prevents: a turn's end dropped after a few resends, which leaves the
    // harness's record running (and its retry busy) once it is back.
    #[test]
    fn a_turn_end_is_sent_again_until_it_is_moot() {
        assert_eq!(report_delay(0), 1_000);
        assert_eq!(report_delay(REPORT_RETRY_MS.len() - 1), 30_000);
        assert_eq!(report_delay(1_000), 30_000);
        assert!(!report_moot(Some(None), "t1"));
        assert!(!report_moot(Some(Some("t1".into())), "t1"));
        assert!(report_moot(Some(Some("t2".into())), "t1"));
        assert!(report_moot(None, "t1"));
    }

    // Prevents: a held restart's words read again as Claude Code's sign-in
    // error when the account's label quotes one ("Invalid API Key Lab"),
    // and replaced by words that say Claude Code refused the sign-in again
    // after it restarted, which it never did: the worker's words stay,
    // with their reason and what to do (PR #2313 review).
    #[tokio::test]
    async fn a_held_restarts_words_stay_whatever_the_accounts_label_says() {
        let root = tempfile::tempdir().unwrap();
        let w = crate::cli::worker::tests_support::worker(root.path());
        crate::cli::worker::tests_support::record_calls(&w);
        let label = "Invalid API Key Lab";
        for (held, words) in [
            (Held::AtWork, crate::cli::accounts::restart_held(label)),
            (
                Held::Relocated,
                crate::cli::accounts::restart_relocated(label),
            ),
        ] {
            let mut sess = crate::cli::sess::Sess::new("c1", "/w");
            let mut turn = Turn::new("t1", now_ms());
            turn.sign_in_retried = true;
            turn.sign_in_label = Some(label.to_string());
            sess.turn = Some(turn);
            w.world().sessions.insert("c1".into(), sess);
            w.end_held("c1", "t1", held).await;
            let report = crate::cli::worker::tests_support::calls(&w)
                .into_iter()
                .rev()
                .find(|(f, p)| f == "harness::turn::report" && p["turn_id"] == "t1")
                .map(|(_, p)| p)
                .expect("the turn's end");
            assert_eq!(report["status"], "failed");
            assert_eq!(report["reason"], words);
            assert_eq!(report["failure"]["retryable"], true);
        }
    }

    // Prevents: a trust card (and the wake it opens with no turn) for a
    // message the person stopped while the folder lookups ran (PR #2225
    // review).
    #[tokio::test]
    async fn no_trust_card_opens_for_a_stopped_turn() {
        let root = tempfile::tempdir().unwrap();
        let w = crate::cli::worker::tests_support::worker(root.path());
        crate::cli::worker::tests_support::record_calls(&w);
        w.world()
            .sessions
            .insert("c1".into(), crate::cli::sess::Sess::new("c1", "/w"));
        for function in ["harness::folders::list", "harness::projects::list"] {
            crate::cli::worker::tests_support::reply(&w, function, |_| json!({}));
        }
        w.with("c1", |s| {
            let mut turn = Turn::new("t1", now_ms());
            turn.stopping = true;
            s.turn = Some(turn);
        });
        let started = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            w.trust_then_start("c1", "t1", &Want::default()),
        )
        .await
        .expect("no card waits for an answer");
        assert!(started.is_none());
        let functions: Vec<String> = crate::cli::worker::tests_support::calls(&w)
            .into_iter()
            .map(|(f, _)| f)
            .collect();
        assert!(
            !functions.iter().any(|f| f == "harness::ask::open"),
            "{functions:?}"
        );
        assert!(
            !functions.iter().any(|f| f == "harness::send"),
            "{functions:?}"
        );
    }

    /// A `claude` nobody has opened yet, as 2.1.358 is after `claude auth
    /// login`: in a terminal it shows its first screens before it asks about
    /// the folder, unless `IS_DEMO` passes them over (with `out/deaf`, not
    /// even then), and `--bg` refuses the folder until it is trusted there.
    const NEVER_OPENED: &str = r#"#!/bin/bash
PATH=/usr/bin:/bin
OUT='@OUT@'
ask() { printf '\033[2J\033[HTrust this folder?\r\n%s\r\n%s No, exit\r\n%s Yes, I trust this folder\r\nenter to confirm\r\n' "$PWD" "$1" "$2"; }
case "$1" in
  --bg)
    if [ ! -e "$OUT/trusted" ]; then
      echo "Workspace not trusted. Run \`claude\` in $PWD once and accept the trust prompt, then retry."
      exit 1
    fi
    echo "backgrounded · 00000001" ;;
  agents) echo '[{"id":"00000001","pid":7,"kind":"background","sessionId":"00000001-0000-4000-8000-000000000000","status":"idle"}]' ;;
  attach) stty raw -echo; printf '\033[?2004h\033[2J\033[H❯ \r\n? for shortcuts\r\n'; exec cat >> "$OUT/typed" ;;
  "")
    stty raw -echo
    if [ "$IS_DEMO" != 1 ] || [ -e "$OUT/deaf" ]; then
      printf '\033[2J\033[HWelcome to Claude Code v2.1.358\r\n  ░░░ ▓▓██\r\nChoose the text style that looks best with your terminal\r\n❯ ✔ Auto (match terminal)\r\n    Dark mode\r\n'
      exec cat > /dev/null
    fi
    yes=; ask '❯' ' '
    while IFS= read -rsn1 key; do
      case "$key" in
        B) yes=1; ask ' ' '❯' ;;
        ''|$'\r') [ -n "$yes" ] || exit 1
          touch "$OUT/trusted"; printf '\033[2J\033[H❯ \r\n← for agents\r\n' ;;
        $'\003') exit 0 ;;
      esac
    done ;;
esac
"#;

    /// The first message of a conversation where Claude Code was never
    /// opened: the card about the folder opens, the person says yes on it,
    /// and the harness hands over the turn that answer opens (`t2`).
    async fn first_message_answered(root: &Path, deaf: bool) -> Arc<Worker> {
        use crate::cli::worker::tests_support as support;
        use std::os::unix::fs::PermissionsExt;
        let out = root.join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::create_dir_all(root.join("acme")).unwrap();
        if deaf {
            std::fs::write(out.join("deaf"), "").unwrap();
        }
        let w = support::worker(root);
        let script = NEVER_OPENED.replace("@OUT@", &out.display().to_string());
        std::fs::write(&w.config.claude_bin, script).unwrap();
        let exec = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&w.config.claude_bin, exec).unwrap();
        support::record_calls(&w);
        support::reply(&w, "harness::send", |_| json!({ "queued": true }));
        let turn = |turn_id: &str, entry: &str, text: &str| {
            json!({
                "session_id": "c1", "turn_id": turn_id, "harness": NS, "model": "opus",
                "cwd": root.join("acme").to_string_lossy(), "user_entry_id": entry,
                "message": { "role": "user", "content": [{ "type": "text", "text": text }] },
            })
        };
        let taken = json!({ "accepted": true });
        assert_eq!(
            w.on_turn(turn("t1", "e_1", "a page for my plants")).await,
            taken
        );
        let opened = called(&w, "harness::ask::open", |_| true).await;
        assert_eq!(opened["turn_id"], "t1");
        // The turn that asked ends on its card.
        called(&w, "harness::turn::report", |p| p["turn_id"] == "t1").await;
        let answer = json!({
            "session_id": "c1", "question_id": opened["question_id"], "by": { "channel": "chat" },
            "answers": [{ "header": "Folder", "choice": crate::cli::ask::TRUST }],
        });
        assert_eq!(w.on_answer(answer).await, json!({ "delivered": true }));
        let woke = called(&w, "harness::send", |_| true).await;
        let entry = marker_entry_id(woke["idempotency_key"].as_str().unwrap());
        assert_eq!(
            w.on_turn(turn("t2", &entry, "Answer sent from the card."))
                .await,
            taken
        );
        w
    }

    /// The first recorded call to `function` that `is` what is looked for.
    async fn called(w: &Worker, function: &str, is: impl Fn(&Value) -> bool) -> Value {
        let until = now_ms() + 30_000;
        loop {
            let calls = crate::cli::worker::tests_support::calls(w);
            if let Some((_, payload)) = calls.iter().find(|(f, p)| f == function && is(p)) {
                return payload.clone();
            }
            assert!(now_ms() < until, "no such {function}: {calls:#?}");
            sleep_ms(50).await;
        }
    }

    // Prevents: the first message on a new computer (an account signed in
    // from the app, Claude Code never opened by anybody) answered by nothing:
    // the worker opened Claude Code to trust the folder, met its first
    // screens in place of the question, waited 40 s and gave up.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_first_message_where_claude_code_was_never_opened_is_typed() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = first_message_answered(&root, false).await;
        let until = now_ms() + 30_000;
        loop {
            let typed = std::fs::read_to_string(root.join("out/typed")).unwrap_or_default();
            if typed.contains("a page for my plants") {
                assert!(!typed.contains("Answer sent"), "{typed}");
                break;
            }
            let calls = crate::cli::worker::tests_support::calls(&w);
            let ended = calls
                .iter()
                .find(|(f, p)| f == "harness::turn::report" && p["turn_id"] == "t2");
            assert!(ended.is_none(), "{ended:?}");
            assert!(now_ms() < until, "the message was not typed");
            sleep_ms(50).await;
        }
        assert!(w.turn_runs("c1", "t2"), "the reply comes in the same turn");
        w.stop();
    }

    // Prevents: a question about the folder that never comes ending the
    // conversation in silence: the turn fails with what the person can do,
    // says so in a row of the Chat, and reports it where the apps read it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_folder_that_could_not_be_trusted_says_why_in_the_chat() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = first_message_answered(&root, true).await;
        let report = called(&w, "harness::turn::report", |p| p["turn_id"] == "t2").await;
        assert_eq!(report["status"], "failed");
        let reason = report["reason"].as_str().unwrap();
        // Claude Code's own words, and what its terminal showed.
        let folder = root.join("acme");
        let run = format!("Run `claude` in {} once", folder.display());
        assert!(reason.contains(&run), "{reason}");
        assert!(
            reason.contains("Welcome to Claude Code v2.1.358 · Choose the text style"),
            "{reason}"
        );
        assert_eq!(report["result_error"], reason);
        let row = called(&w, "session::append", |p| {
            p["custom"]["custom_type"] == "error"
        })
        .await;
        assert_eq!(row["entry_id"], "e_t2_error");
        assert_eq!(row["origin"]["turn_id"], "t2");
        assert_eq!(row["custom"]["data"]["summary"], reason);
        assert!(!root.join("out/typed").exists());
        w.stop();
    }

    // Prevents: a turn that fails for a reason with no code (Claude Code
    // exited) stopping with no word in the conversation, or one that ended
    // well, or was stopped, given a failure.
    #[tokio::test]
    async fn only_a_failed_turn_has_a_failure_in_the_chat() {
        use crate::cli::worker::tests_support as support;
        let root = tempfile::tempdir().unwrap();
        for (status, extra, says) in [
            (
                "failed",
                json!({ "reason": "Claude Code exited.", "error_kind": "agent_exited" }),
                Some((TURN_FAILED_CODE, "Claude Code exited.")),
            ),
            (
                "failed",
                skip_refused("not as root"),
                Some((crate::cli::skip::REFUSED_CODE, "not as root")),
            ),
            (
                "failed",
                json!({}),
                Some((
                    TURN_FAILED_CODE,
                    "Claude Code ended the turn and did not say why.",
                )),
            ),
            ("completed", json!({}), None),
            ("cancelled", json!({}), None),
        ] {
            let w = support::worker(root.path());
            support::record_calls(&w);
            let mut sess = crate::cli::sess::Sess::new("c1", "/w");
            sess.turn = Some(Turn::new("t1", now_ms()));
            w.world().sessions.insert("c1".into(), sess);
            w.end_turn_of("c1", Some("t1"), status, extra, false).await;
            let calls = support::calls(&w);
            let rows: Vec<_> = calls
                .iter()
                .filter(|(f, _)| f == "session::append")
                .map(|(_, p)| &p["custom"]["data"])
                .map(|d| (d["code"].as_str().unwrap(), d["summary"].as_str().unwrap()))
                .collect();
            assert_eq!(rows, says.into_iter().collect::<Vec<_>>(), "{status}");
            let report = calls
                .iter()
                .find(|(f, _)| f == "harness::turn::report")
                .map(|(_, p)| p)
                .unwrap();
            assert_eq!(report["status"], status);
            assert_eq!(report["result_error"].as_str(), says.map(|(_, why)| why));
        }
    }

    // Prevents: the person sent to trust the folder in `~/.claude`, when the
    // conversation's account has a folder, and answers, of its own.
    #[test]
    fn the_way_to_trust_a_folder_names_the_accounts_own() {
        let said = "Workspace not trusted. Run `claude` in /w once";
        let env = Path::new("/home/ana/claude accounts/work");
        let why = still_not_trusted(said, &Ok(Trusting::NotAsked), Some(env));
        assert!(
            why.contains("`env CLAUDE_CONFIG_DIR='/home/ana/claude accounts/work' claude`"),
            "{why}"
        );
        let why = still_not_trusted(said, &Ok(Trusting::Unanswered(String::new())), None);
        assert!(
            why.contains(said) && why.ends_with("it showed nothing."),
            "{why}"
        );
        assert!(!why.contains("CLAUDE_CONFIG_DIR"), "{why}");
    }

    #[test]
    fn a_command_for_another_session_is_told_from_a_sentence() {
        for text in ["/clear", "/Reset", "/new"] {
            assert_eq!(other_session(text), Some(OtherSession::Command), "{text}");
        }
        for (text, words) in [
            ("/clear the table", "\"/clear\" the table"),
            ("/new\nroute for this", "\"/new\"\nroute for this"),
        ] {
            let sentence = OtherSession::Sentence(words.into());
            assert_eq!(other_session(text), Some(sentence), "{text}");
        }
        for text in ["/clearance", "/news", "clear", "/", "", "/compact"] {
            assert_eq!(other_session(text), None, "{text}");
        }
    }

    #[test]
    fn an_idle_look_counts_for_its_own_turn_only() {
        let mut turn = Turn::new("t_a", 0);
        assert_eq!(look_idle(Some(&mut turn), "t_a", 10), IdleLook::First);
        assert_eq!(turn.idle_since, Some(10));
        assert_eq!(look_idle(Some(&mut turn), "t_a", 20), IdleLook::Again);
        // Taken for t_a, seen once t_b runs: not t_b's second look.
        let mut next = Turn::new("t_b", 15);
        assert_eq!(look_idle(Some(&mut next), "t_a", 20), IdleLook::Replaced);
        assert_eq!(next.idle_since, None);
        assert_eq!(look_idle(None, "t_a", 20), IdleLook::Replaced);
    }
}
