//! Claude Code's account question (chat-harnesses H25): a session another
//! account started, resumed in the folder of the conversation's account.
//!
//! Each Claude Code session records the account it started as. Resumed in a
//! folder signed in as another account (a conversation moved to its
//! account's folder, `folder.rs`), Claude Code 2.1.346 does not send the
//! first message: it asks "This session belongs to another account" (Exit
//! Claude Code, Change login, Copy to `<account>` and continue), then
//! "Copy this session to `<account>`?" (Continue, Go Back), and holds the
//! message until one is chosen. `--fork-session` asks the same.
//!
//! The person chose the account (the conversation's own, or its project's
//! pin), so the worker answers for them: it copies the conversation to that
//! account and continues, says so in the Chat, and follows the copy, which a
//! resumed session writes under a new Claude session id (a session that was
//! a copy already keeps its id). The message waiting in Claude Code then
//! runs there. The new id is taken from the first hook, stream request or
//! listing that names it (`copy_pending`), so its cards and live text reach
//! the Chat from the start. A question shown in a folder the conversation no longer wants
//! is left alone: the session never started anything, so it is not busy,
//! and the turn moves it to the account's folder instead (`ensure_claude`).
//! Nothing is ever typed into the question: its Enter would choose
//! "Exit Claude Code", which leaves the session for the agents list. A turn
//! whose question is not answered fails and stops the session, so the held
//! message never runs ahead of the next one.

use std::sync::Arc;
use std::time::Duration;

use crate::cli::bg;
use crate::cli::pane::{self, AccountQuestion, Pane};
use crate::cli::sess::Sess;
use crate::cli::util::now_ms;
use crate::cli::worker::Worker;

/// How long answering both questions may take.
const ANSWER_BUDGET_MS: u64 = if cfg!(test) { 8_000 } else { 20_000 };
/// How long the answer waits for the daemon to list the copy's session id
/// (later, a hook, a request or `liveness` names it).
const COPY_LISTED_MS: u64 = if cfg!(test) { 2_000 } else { 15_000 };
/// How long Claude Code may take to draw the session or a dialog again.
pub(crate) const DRAW_MS: u64 = if cfg!(test) { 1_500 } else { 3_000 };

/// How long a turn held by the account question, whose session could not
/// be stopped, asks its daemon whether the session ended: the liveness
/// pass waits on it.
const ENDED_CHECK_MS: u64 = if cfg!(test) { 3_000 } else { 5_000 };

pub(crate) const DOWN: &[u8] = b"\x1b[B";
pub(crate) const UP: &[u8] = b"\x1b[A";

impl Worker {
    /// Answers the account question `pane` shows, if any, when the session
    /// runs in the folder of the conversation's account: copies the
    /// conversation to that account, continues, and follows the copy.
    /// `Ok(true)` once it answered; `Ok(false)` when no question shows, or
    /// it is not this folder's to answer. `turn`: the turn it is answered
    /// for, if it is about one ([`Self::question_is_ours`]).
    pub async fn settle_account_question(
        self: &Arc<Self>,
        id: &str,
        pane: &Pane,
        turn: Option<&str>,
    ) -> Result<bool, String> {
        let Some(question) = pane::account_question(&pane.screen()) else {
            return Ok(false);
        };
        if !self.question_is_ours(id, &pane.id, turn).await? {
            return Ok(false);
        }
        // The turn checked again after the lookup, and the copy claimed for
        // it, in one state update: one replaced or stopped meanwhile leaves
        // the dialog and the copy's state as they are. From the Continue on,
        // the copy runs under an id not known yet.
        let claimed = self
            .with(id, |s| {
                if turn.is_some_and(|t| {
                    s.turn
                        .as_ref()
                        .is_none_or(|current| current.id != t || current.stopping)
                }) {
                    return None;
                }
                s.copy_pending = true;
                Some(s.claude_session_id.clone())
            })
            .flatten();
        let Some(old) = claimed else {
            return Err(format!(
                "the turn {} no longer runs",
                turn.unwrap_or_default()
            ));
        };
        let account = question.account().map(str::to_string);
        tracing::info!(session = %id, account = ?account, "Claude Code asks whether to copy the conversation to the folder's account; copying it");
        if let Err(error) = answer(pane).await {
            self.with(id, |s| s.copy_pending = false);
            return Err(error);
        }
        let config = self.claude_config(id);
        let listed = copy_session_id(&config, &pane.id, old.as_deref()).await;
        let adopted = match &listed {
            Some(new) => self.adopt_copy(id, new),
            None => false,
        };
        let pending = self.with(id, |s| s.copy_pending) == Some(true);
        tracing::info!(session = %id, old = ?old, listed = ?listed, adopted, pending, "Claude Code continues the conversation as the folder's account");
        let to = account
            .map(|a| format!("the account {a}"))
            .unwrap_or_else(|| "this conversation's account".into());
        self.notice(
            id,
            &format!(
                "Another account started this conversation in Claude Code, so Claude Code copied it to {to}; it goes on there."
            ),
        )
        .await;
        Ok(true)
    }

    /// Whether the question in the background session `bg` is the worker's
    /// to answer: the conversation still runs there, in the folder of its
    /// account. `turn`: the turn it is about (else the one running now); one
    /// that no longer runs is no one's to check (an error, and nothing is
    /// recorded).
    async fn question_is_ours(
        self: &Arc<Self>,
        id: &str,
        bg: &str,
        turn: Option<&str>,
    ) -> Result<bool, String> {
        if let Some(turn) = turn.filter(|t| !self.turn_is(id, t)) {
            return Err(format!("the turn {turn} no longer runs"));
        }
        // An account with no folder fails the turn that asked, if it still
        // runs (recorded on that turn only).
        let asking = turn
            .map(str::to_string)
            .or_else(|| self.with(id, |s| s.turn_id()).flatten());
        let wanted = match self.account_folder(id).await {
            Ok(wanted) => wanted,
            Err(failure) => {
                let message = failure.reason();
                self.keep_failure(id, asking.as_deref(), failure);
                return Err(message);
            }
        };
        let Some((folder, bg_id)) = self.with(id, |s| (s.config_dir.clone(), s.bg.clone())) else {
            return Err("conversation gone".into());
        };
        Ok(folder == wanted && bg_id.as_deref() == Some(bg))
    }

    /// Follows the copy `new` of conversation `id` from its start, past
    /// what was handled. Answers whether the id changed.
    pub fn adopt_copy(self: &Arc<Self>, id: &str, new: &str) -> bool {
        let left = self.with(id, |s| s.claude_session_id.clone()).flatten();
        let changed = self.with(id, |s| adopt(s, new)) == Some(true);
        if changed {
            self.left_for_a_copy(left);
            self.save_state();
        }
        changed
    }

    /// The conversation whose Claude Code session is `claude` (a main
    /// thread's id). An id no conversation has yet is the copy of the one
    /// waiting for its copy's id (`copy_pending`), in `cwd` when known: it
    /// is taken on the spot.
    pub fn conversation_of_claude(
        self: &Arc<Self>,
        claude: &str,
        cwd: Option<&str>,
    ) -> Option<String> {
        let (adopted, left) = {
            let mut w = self.world();
            if let Some(s) = w
                .sessions
                .values()
                .find(|s| s.parent.is_none() && s.claude_session_id.as_deref() == Some(claude))
            {
                return Some(s.session_id.clone());
            }
            let mut waiting = w
                .sessions
                .values_mut()
                .filter(|s| s.parent.is_none() && s.copy_pending && cwd.is_none_or(|c| c == s.cwd));
            let s = waiting.next()?;
            if waiting.next().is_some() {
                // Two copies on their way: the id says nothing of which.
                return None;
            }
            let left = s.claude_session_id.clone();
            adopt(s, claude);
            (s.session_id.clone(), left)
        };
        self.left_for_a_copy(left);
        tracing::info!(session = %adopted, claude = %claude, "the copy's Claude session id, named by Claude Code");
        self.save_state();
        Some(adopted)
    }

    /// [`Self::settle_account_question`] outside a launch (after the message
    /// was typed, or from `liveness`): holds the conversation's launch lock
    /// meanwhile. `None` when a launch or another answer holds it, or no
    /// terminal is attached.
    pub async fn settle_account_question_now(
        self: &Arc<Self>,
        id: &str,
        turn: Option<&str>,
    ) -> Option<Result<bool, String>> {
        let launching = self.with(id, |s| s.launching.clone())?;
        let _launching = launching.try_lock().ok()?;
        let pane = self.pane(id)?;
        let settled = self.settle_account_question(id, &pane, turn).await;
        if let Err(reason) = &settled {
            tracing::warn!(session = %id, %reason, "answering Claude Code's account question failed");
        }
        Some(settled)
    }

    /// Answers the question for the turn `turn_id`, or fails the turn when
    /// the answer failed.
    pub async fn answer_or_fail(self: &Arc<Self>, id: &str, turn_id: &str) {
        let bg = self.pane(id).map(|p| p.id.clone());
        if let (Some(Err(reason)), Some(bg)) = (
            self.settle_account_question_now(id, Some(turn_id)).await,
            bg,
        ) {
            self.fail_on_account_question(id, turn_id, &bg, Some(&reason))
                .await;
        }
    }

    /// Watches the terminal a moment after the message of `turn_id` was
    /// typed: the account question shows once Claude Code takes the first
    /// message.
    pub async fn watch_account_question(self: &Arc<Self>, id: &str, turn_id: &str) {
        let until = now_ms() + if cfg!(test) { 1_500 } else { 6_000 };
        while now_ms() < until {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let Some(pane) = self.pane(id) else {
                return;
            };
            // Replaced (or ended) meanwhile: the question is the next
            // turn's to settle, not this one's.
            if !self.turn_is(id, turn_id) {
                return;
            }
            if pane::account_question(&pane.screen()).is_some() {
                self.answer_or_fail(id, turn_id).await;
                return;
            }
        }
    }

    /// Ends the turn `turn_id`, held by an account question the worker did
    /// not answer (`reason`: why), and stops the background session `bg`
    /// that holds its message: the message never runs ahead of the next
    /// one, and the next turn starts Claude Code where the conversation's
    /// account runs.
    pub async fn fail_on_account_question(
        self: &Arc<Self>,
        id: &str,
        turn_id: &str,
        bg: &str,
        reason: Option<&str>,
    ) {
        // Only for the turn that asked, still running: a replaced one's
        // session is the next turn's now, never stopped for it.
        if !self.turn_is(id, turn_id) {
            tracing::info!(session = %id, turn = %turn_id, "the turn the account question held no longer runs: nothing is stopped for it");
            return;
        }
        let config = self.claude_config(id);
        self.set_pane(id, None);
        // Never into the session: no command, no folder to sign in from.
        let then = match bg::stop(&config, bg).await {
            Ok(()) => "Claude Code stopped without running the message; send it again.",
            // The stop failed (or timed out): what its daemon lists now,
            // asked within a short while (the liveness pass waits on it).
            Err(error) => match crate::cli::folder::listed_within(
                &config,
                bg,
                Duration::from_millis(ENDED_CHECK_MS),
            )
            .await
            {
                Some(false) => {
                    tracing::warn!(%error, session = %id, %bg, "stopping a session held by the account question failed, but it ended");
                    "Claude Code's session ended without running the message; send it again."
                }
                Some(true) => {
                    tracing::warn!(%error, session = %id, %bg, "stopping a session held by the account question failed, and it still runs");
                    "Claude Code still waits on that question and could not be stopped: retry this conversation (Claude Code accounts in the iii app or the ADE show the account's state)."
                }
                None => {
                    tracing::warn!(%error, session = %id, %bg, "stopping a session held by the account question failed, and its daemon did not say in time whether it ended");
                    "Claude Code could not be stopped, and the worker could not confirm that its session ended: retry this conversation (Claude Code accounts in the iii app or the ADE show the account's state)."
                }
            },
        };
        let why = reason.map(|r| format!(" ({r})")).unwrap_or_default();
        self.end_turn_of(
            id,
            Some(turn_id),
            "failed",
            serde_json::json!({
                "reason": format!(
                    "Another account started this conversation in Claude Code, and Claude Code asked whether to copy it to the account it runs as now; the Chat did not answer{why}. {then}"
                ),
                "error_kind": "agent_exited",
            }),
            false,
        )
        .await;
    }

    /// For the turn `turn_id` whose prompt has not shown, held by the
    /// account question in `pane`: answered when it is the worker's to
    /// answer, else the turn fails. Nothing when a launch or an answer
    /// holds the conversation.
    pub async fn on_held_question(self: &Arc<Self>, id: &str, turn_id: &str, pane: &Pane) {
        let Some(launching) = self.with(id, |s| s.launching.clone()) else {
            return;
        };
        let Ok(guard) = launching.try_lock() else {
            return;
        };
        match self.question_is_ours(id, &pane.id, Some(turn_id)).await {
            Ok(true) => {
                drop(guard);
                let me = self.clone();
                let (id, turn_id) = (id.to_string(), turn_id.to_string());
                tokio::spawn(async move { me.answer_or_fail(&id, &turn_id).await });
            }
            Ok(false) => {
                self.fail_on_account_question(
                    id,
                    turn_id,
                    &pane.id,
                    Some("the conversation runs on another account now"),
                )
                .await
            }
            Err(reason) => {
                self.fail_on_account_question(id, turn_id, &pane.id, Some(&reason))
                    .await
            }
        }
    }

    /// Whether the background session `bg` of the conversation shows, now,
    /// Claude Code quiet enough to restart on its sign-in, whatever its
    /// daemon lists it as ([`pane::quiet_for_restart`]: at its prompt with
    /// no choice of the person's, or waiting only on its sign-in). None
    /// when it cannot say: nothing drawn within `within` (a client
    /// attached anew draws a moment later), or no client attaches. Attaches
    /// to look.
    pub async fn quiet_for_restart(
        self: &Arc<Self>,
        id: &str,
        bg: &str,
        within: Duration,
    ) -> Option<bool> {
        let pane = match self.attach(id, bg).await {
            Ok(pane) => pane,
            Err(error) => {
                tracing::debug!(session = %id, %bg, %error, "no client attaches to read the terminal");
                return None;
            }
        };
        let until = std::time::Instant::now() + within;
        loop {
            if let Some(quiet) = pane::quiet_for_restart(&pane.screen()) {
                return Some(quiet);
            }
            if std::time::Instant::now() >= until || !pane.alive() {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Whether the background session `bg` of the conversation shows, now,
    /// Claude Code waiting only on its sign-in ([`pane::sign_in_wait`]):
    /// its login choice, the account question, or its prompt under its
    /// sign-in error; never a permission prompt or another choice of the
    /// person's. A terminal that shows nothing yet (a client attached anew)
    /// is not. Attaches to look.
    pub async fn waits_on_sign_in(self: &Arc<Self>, id: &str, bg: &str) -> bool {
        match self.attach(id, bg).await {
            Ok(pane) => pane::sign_in_wait(&pane.screen()),
            Err(_) => false,
        }
    }

    /// Whether the background session `bg` of the conversation waits on the
    /// account question: it never started anything, so it is not busy, and
    /// a turn may stop it to run in another folder. Attaches to look.
    pub async fn held_by_account_question(self: &Arc<Self>, id: &str, bg: &str) -> bool {
        let Ok(pane) = self.attach(id, bg).await else {
            return false;
        };
        let until = now_ms() + DRAW_MS;
        loop {
            let screen = pane.screen();
            if pane::account_question(&screen).is_some() {
                return true;
            }
            if now_ms() >= until || !pane.alive() {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
}

/// Follows the copy `new` from its start, past what was handled (as a copy
/// for another model, `ensure_claude`). Answers whether the id changed.
fn adopt(s: &mut Sess, new: &str) -> bool {
    s.copy_pending = false;
    if s.claude_session_id.as_deref() == Some(new) {
        return false;
    }
    s.claude_session_id = Some(new.to_string());
    s.offset = 0;
    s.partial.clear();
    s.tail_bytes = None;
    s.floor = s.last_ts.clone();
    true
}

/// Chooses "Copy to … and continue", then "Continue", reading the dialog
/// after each key, until neither question shows.
async fn answer(pane: &Pane) -> Result<(), String> {
    let until = now_ms() + ANSWER_BUDGET_MS;
    loop {
        if !pane.alive() {
            return Err("the session's terminal closed".into());
        }
        let shown = pane::account_question(&pane.screen());
        match &shown {
            None => return Ok(()),
            Some(AccountQuestion::Belongs { .. }) => {
                choose(
                    pane,
                    "Copy to",
                    |o| o.starts_with("Copy to"),
                    DOWN,
                    |_| true,
                )
                .await?
            }
            Some(AccountQuestion::Copy { .. }) => {
                choose(
                    pane,
                    "Continue",
                    |o| o.starts_with("Continue"),
                    UP,
                    |_| true,
                )
                .await?
            }
        }
        // Read the next step once Claude Code drew it: an Enter on a screen
        // not redrawn yet would choose in the next dialog.
        let drawn = now_ms() + DRAW_MS;
        while now_ms() < drawn
            && std::mem::discriminant(&pane::account_question(&pane.screen()))
                == std::mem::discriminant(&shown)
        {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if now_ms() >= until {
            return Err("Claude Code still asks which account continues the conversation".into());
        }
    }
}

/// The option the dialog's `❯` points at, if one is drawn.
fn selected(pane: &Pane) -> Option<String> {
    pane::open_dialog(&pane.screen())
        .as_deref()
        .and_then(pane::selected_option)
}

/// Moves the dialog's selection with `key` to the option `wanted` accepts
/// (`option` names it in errors), then presses Enter. After each key it
/// waits for Claude Code to draw the selection again, so no key goes out on
/// a stale reading (one too many could wrap to "Exit Claude Code"). `same`
/// reads the screen each key is chosen from: false (another dialog drawn
/// meanwhile) sends nothing more.
pub(crate) async fn choose(
    pane: &Pane,
    option: &str,
    wanted: impl Fn(&str) -> bool,
    key: &[u8],
    same: impl Fn(&str) -> bool,
) -> Result<(), String> {
    let write = |bytes: &[u8]| pane.write(bytes).map_err(|e| e.to_string());
    for _ in 0..6 {
        let screen = pane.screen();
        if !same(&screen) {
            return Err("another dialog took its place".into());
        }
        let Some(before) = pane::open_dialog(&screen)
            .as_deref()
            .and_then(pane::selected_option)
        else {
            return Err("the dialog's selection could not be read".into());
        };
        if wanted(&before) {
            return write(b"\r");
        }
        write(key)?;
        let drawn = now_ms() + DRAW_MS;
        loop {
            tokio::time::sleep(Duration::from_millis(80)).await;
            if selected(pane).is_some_and(|now| now != before) {
                break;
            }
            if now_ms() >= drawn {
                return Err(format!(
                    "the dialog did not move off \"{before}\" toward \"{option}\""
                ));
            }
        }
    }
    Err(format!("the option \"{option}\" could not be chosen"))
}

/// The Claude session id the daemon lists for `bg` once the copy runs,
/// when it differs from `old`; `None` when the listing does not show
/// another in time (the session kept its id, or the daemon is slow:
/// `copy_pending` then takes the first id named later).
async fn copy_session_id(
    config: &crate::cli::config::Config,
    bg: &str,
    old: Option<&str>,
) -> Option<String> {
    let until = now_ms() + COPY_LISTED_MS;
    loop {
        if let Ok(Some(row)) = bg::find(config, bg).await
            && let Some(new) = row.session_id.filter(|new| Some(new.as_str()) != old)
        {
            return Some(new);
        }
        if now_ms() >= until {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::Path;

    /// A `claude` whose `attach` draws the account question in a raw
    /// terminal and follows the keys like Claude Code 2.1.346, then the
    /// prompt; `agents` lists the session under `u1` until the copy ran,
    /// then under `u2`.
    fn fake_worker(root: &Path) -> Arc<Worker> {
        fake_worker_with(root, &account_question_script(root))
    }

    /// The `claude` of [`fake_worker`].
    fn account_question_script(root: &Path) -> String {
        let copied = root.join("copied");
        let script = format!(
            r#"#!/bin/bash
echo "${{CLAUDE_CONFIG_DIR:--}} $*" >> '{calls}'
case "$1" in
agents)
  if [ -e '{root}/stopped' ]; then echo '[]'; exit 0; fi
  if [ -e '{copied}' ]; then sid=u2; else sid=u1; fi
  echo "[{{\"id\":\"ab12cd34\",\"pid\":7,\"kind\":\"background\",\"sessionId\":\"$sid\",\"status\":\"waiting\",\"waitingFor\":\"dialog open\",\"state\":\"blocked\"}}]"
  ;;
stop) touch '{root}/stopped' ;;
rm) ;;
--bg) rm -f '{root}/stopped'; touch '{root}/resumed'; echo 'backgrounded · ab12cd34' ;;
attach)
  if [ -e '{root}/resumed' ]; then printf '\033[?2004h⏺ hi\r\n──\r\n❯ \r\n──\r\n? for shortcuts\r\n'; sleep 5; exit 0; fi
  stty raw -echo 2>/dev/null
  rule='▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔'
  belongs() {{
    printf '\033[2J\033[H❯ hello\r\n%s\r\n This session belongs to another account\r\n\r\n Started as    another account\r\n Logged in as  me@work.dev\r\n\r\n' "$rule"
    for i in 0 1 2; do
      case $i in 0) o='Exit Claude Code';; 1) o='Change login';; 2) o='Copy to me@work.dev and continue';; esac
      if [ $i = $1 ]; then printf ' ❯ %s\r\n' "$o"; else printf '   %s\r\n' "$o"; fi
    done
    printf '\r\n enter to confirm · esc to exit\r\n'
  }}
  confirm() {{
    printf '\033[2J\033[H%s\r\n Copy this session to me@work.dev?\r\n Continuing shares its history.\r\n\r\n' "$rule"
    if [ $1 = 0 ]; then printf ' ❯ Continue\r\n   Go Back\r\n'; else printf '   Continue\r\n ❯ Go Back\r\n'; fi
    printf '\r\n enter to confirm · esc to cancel\r\n'
  }}
  screen=belongs; sel=0; belongs 0
  while IFS= read -rsn1 k; do
    if [ "$k" = $'\033' ]; then
      read -rsn2 rest
      case "$rest" in '[B') sel=$((sel+1)); [ $sel -gt 2 ] && sel=2;; '[A') sel=$((sel-1)); [ $sel -lt 0 ] && sel=0;; esac
    elif [ -z "$k" ] || [ "$k" = $'\r' ]; then
      if [ $screen = belongs ]; then
        [ $sel = 2 ] || {{ echo "chose $sel" >> '{calls}'; exit 0; }}
        screen=confirm; sel=1
      else
        [ $sel = 0 ] || {{ screen=belongs; sel=0; belongs 0; continue; }}
        touch '{copied}'
        printf '\033[?2004h\033[2J\033[H⏺ hi\r\n──\r\n❯ \r\n──\r\n? for shortcuts\r\n'
        sleep 5; exit 0
      fi
    fi
    if [ $screen = belongs ]; then belongs $sel; else confirm $sel; fi
  done
  ;;
esac
"#,
            calls = root.join("calls").display(),
            copied = copied.display(),
            root = root.display(),
        );
        script
    }

    /// A worker whose `claude` is `script`, following conversation `c1`
    /// (background session `ab12cd34`, Claude session `u1`).
    pub(crate) fn fake_worker_with(root: &Path, script: &str) -> Arc<Worker> {
        let engine = crate::accounts::testing::FakeEngine::new(|id, _| match id {
            // No tmux on this engine: the account a notice names is left
            // out (`in_use.rs`).
            crate::accounts::ACCOUNTS_LIST_FN => Err(iii_sdk::Error::Remote {
                code: "function_not_found".into(),
                message: "no function".into(),
                stacktrace: None,
            }),
            other => panic!("unexpected {other}"),
        });
        fake_worker_on(root, script, engine)
    }

    /// [`fake_worker_with`], its tmux answered by `engine`.
    pub(crate) fn fake_worker_on(
        root: &Path,
        script: &str,
        engine: crate::accounts::testing::FakeEngine,
    ) -> Arc<Worker> {
        use std::os::unix::fs::PermissionsExt;
        let bin = root.join("claude");
        // Put in place whole: the one of the worker before may still run.
        let new = root.join("claude.new");
        std::fs::write(&new, script).unwrap();
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(&new, &bin).unwrap();
        let config = crate::cli::config::Config {
            claude_bin: bin,
            claude_args: Vec::new(),
            config_dir: root.join("slot"),
            config_dir_env: None,
            state_dir: root.join("state"),
            stream: true,
            proxy_port: 0,
            compact: false,
            debug: false,
            others_content: Vec::new(),
            engine_url: None,
            connection: Default::default(),
        };
        std::fs::create_dir_all(&config.state_dir).unwrap();
        let w = Worker::with_accounts(
            iii_sdk::IIIClient::new("ws://127.0.0.1:9"),
            config,
            Arc::new(crate::accounts::TmuxAccounts::new(engine)),
        );
        let mut s = crate::cli::sess::Sess::new("c1", "/home/dev/app");
        s.bg = Some("ab12cd34".into());
        s.claude_session_id = Some("u1".into());
        s.started = true;
        s.offset = 120;
        s.last_ts = Some("2026-12-13T13:30:00.000Z".into());
        w.world().sessions.insert("c1".into(), s);
        crate::cli::worker::tests_support::record_calls(&w);
        w
    }

    pub(crate) fn calls(root: &Path) -> Vec<String> {
        std::fs::read_to_string(root.join("calls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    // Prevents: a conversation moved to its account's folder stuck on
    // Claude Code's account question, its message never sent (the Easy
    // Ponto conversation on the VPS, 2026-12-13).
    #[tokio::test]
    async fn the_account_question_is_answered_with_a_copy_that_is_followed() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = fake_worker(root);
        assert!(w.held_by_account_question("c1", "ab12cd34").await);
        let pane = w.pane("c1").expect("attached");
        assert!(w.settle_account_question("c1", &pane, None).await.unwrap());
        // Copy to …, then Continue: never Exit Claude Code, never Go Back.
        assert!(root.join("copied").exists(), "{:?}", calls(root));
        assert!(!calls(root).iter().any(|c| c.starts_with("chose")));
        // The copy is followed from its start, past what was handled.
        let (claude, offset, floor) = w
            .with("c1", |s| {
                (s.claude_session_id.clone(), s.offset, s.floor.clone())
            })
            .unwrap();
        assert_eq!(claude.as_deref(), Some("u2"));
        assert_eq!(w.terminals().answered, ["u1"]);
        assert_eq!(offset, 0);
        assert_eq!(floor.as_deref(), Some("2026-12-13T13:30:00.000Z"));
        assert!(pane::shows_prompt(&pane.screen()));
        assert!(pane::account_question(&pane.screen()).is_none());
        // Said in the Chat.
        let notices = crate::cli::worker::tests_support::notices(&w);
        assert!(
            notices
                .iter()
                .any(|n| n.contains("copied it to the account me@work.dev")),
            "{notices:?}"
        );
        w.stop();
    }

    // Prevents: a session held by the account question taken for busy, so
    // the turn typed into the question instead of moving the conversation
    // back to the account that started it (the Easy Ponto conversation set
    // to the global account while stuck in sergio's folder).
    #[tokio::test]
    async fn a_session_held_by_the_question_moves_to_the_conversations_folder() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = fake_worker(root);
        let work = root.join("accounts/work");
        let app = root.join("app");
        std::fs::create_dir_all(&app).unwrap();
        let cwd = app.to_string_lossy().into_owned();
        let project = work
            .join("projects")
            .join(crate::cli::worker::slug_for(&cwd));
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("u1.jsonl"), "{\"a\":1}\n").unwrap();
        w.with("c1", |s| {
            s.cwd = cwd.clone();
            s.config_dir = Some(work.clone());
            s.launch = Some(crate::cli::sess::Launch {
                version: crate::cli::sess::LAUNCH_VERSION,
                hooks: false,
                stream: false,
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
        let want = crate::cli::sess::Want {
            model: None,
            effort: None,
            skip_permissions: None,
            auto_compact: None,
        };
        let started = w.ensure_claude("c1", &want).await;
        assert!(
            matches!(started, Ok(true)),
            "{:?} {:?}",
            started.as_ref().err().map(|e| format!("{e:?}")),
            calls(root)
        );
        let calls = calls(root);
        // Stopped where it waited, started again in the global folder.
        assert!(
            calls
                .iter()
                .any(|c| c == &format!("{} stop ab12cd34", work.display())),
            "{calls:?}"
        );
        assert!(
            calls.iter().any(|c| c.starts_with("- --bg --resume u1")),
            "{calls:?}"
        );
        assert!(!root.join("copied").exists());
        assert_eq!(w.with("c1", |s| s.config_dir.clone()).flatten(), None);
        assert_eq!(
            w.with("c1", |s| s.claude_session_id.clone())
                .flatten()
                .as_deref(),
            Some("u1")
        );
        w.stop();
    }

    // Prevents: a message typed into a dialog the Chat does not know, whose
    // Enter chose an option for the person.
    #[tokio::test]
    async fn a_dialog_the_chat_cannot_answer_fails_the_start_saying_what_it_asks() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = fake_worker_with(
            root,
            &format!(
                "#!/bin/sh\necho \"${{CLAUDE_CONFIG_DIR:--}} $*\" >> '{}'\ncase \"$1\" in agents) echo '[{{\"id\":\"ab12cd34\",\"pid\":7,\"kind\":\"background\",\"sessionId\":\"u1\",\"status\":\"idle\"}}]' ;; attach) printf '\\342\\226\\224\\342\\226\\224\\342\\226\\224\\342\\226\\224\\342\\226\\224\\342\\226\\224\\342\\226\\224\\342\\226\\224\\r\\nSelect model\\r\\n\\342\\235\\257 1. Opus\\r\\n  2. Haiku\\r\\nEnter to confirm \\302\\267 Esc to exit\\r\\n'; sleep 5 ;; esac\n",
                root.join("calls").display()
            ),
        );
        w.with("c1", |s| {
            s.launch = Some(crate::cli::sess::Launch {
                version: crate::cli::sess::LAUNCH_VERSION,
                hooks: false,
                stream: false,
                model: None,
                effort: None,
                config_dir: None,
                skip_permissions: None,
                skip_seen: None,
                mode_reset: false,
                waits_ms: None,
                own_settings: true,
                limited: false,
                auto_compact: None,
                engine_url: None,
            })
        });
        let want = crate::cli::sess::Want {
            model: None,
            effort: None,
            skip_permissions: None,
            auto_compact: None,
        };
        let error = match w.ensure_claude("c1", &want).await {
            Err(crate::cli::turns::EnsureError::Failed(reason)) => reason,
            other => panic!("{other:?}"),
        };
        assert!(
            error.contains("Select model · ❯ 1. Opus · 2. Haiku"),
            "{error}"
        );
        assert!(error.contains("(claude attach ab12cd34)"), "{error}");
        w.stop();
    }

    // Prevents: a turn left running for good when its background session
    // ended while the worker's terminal client stayed (one that left the
    // session for the agents list never says it ended).
    #[tokio::test]
    async fn a_turn_whose_session_ended_under_a_client_that_stayed_fails() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = fake_worker_with(
            root,
            &format!(
                "#!/bin/sh\necho \"${{CLAUDE_CONFIG_DIR:--}} $*\" >> '{}'\ncase \"$1\" in agents) echo '[]' ;; attach) printf 'Agents\\r\\n\\342\\235\\257 ab12cd34\\r\\n'; sleep 5 ;; esac\n",
                root.join("calls").display()
            ),
        );
        let pane = w.attach("c1", "ab12cd34").await.unwrap();
        w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms() - 10_000))
        });
        w.liveness().await;
        let reports = crate::cli::worker::tests_support::turn_reports(&w);
        assert_eq!(reports, [("t1".to_string(), "failed".to_string())]);
        assert!(!pane.alive());
        assert!(w.pane("c1").is_none());
        w.stop();
    }

    // Prevents: a turn the account question held, whose session could not
    // be stopped, sending the person into Claude Code's terminal ("claude
    // attach", its folder's CLAUDE_CONFIG_DIR): it says to retry, and where
    // the account's state shows.
    #[tokio::test]
    async fn an_account_question_that_cannot_be_stopped_sends_no_one_into_a_session() {
        let listed =
            r#"[{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"idle"}]"#;
        // The fixture is the daemon's JSON as it prints it: a row, not an
        // error.
        assert!(serde_json::from_str::<serde_json::Value>(listed).is_ok());
        let listed = format!("echo '{listed}'");
        for (stop, agents, says) in [
            (
                "exit 0",
                listed.as_str(),
                "Claude Code stopped without running the message; send it again.",
            ),
            // The stop failed, but the session is gone.
            (
                "exit 1",
                "echo '[]'",
                "Claude Code's session ended without running the message; send it again.",
            ),
            // The stop failed, and the daemon lists it running.
            (
                "exit 1",
                listed.as_str(),
                "Claude Code still waits on that question and could not be stopped: retry this conversation",
            ),
            // The stop failed, and the daemon does not answer: not a
            // listing's 20 seconds, ten times over.
            (
                "exit 1",
                "exec sleep 30",
                "Claude Code could not be stopped, and the worker could not confirm that its session ended: retry this conversation",
            ),
        ] {
            let root = tempfile::tempdir().unwrap();
            let root = root.path();
            let w = fake_worker_with(
                root,
                &format!("#!/bin/sh\ncase \"$1\" in agents) {agents} ;; stop) {stop} ;; esac\n"),
            );
            w.with("c1", |s| {
                s.config_dir = Some(root.join("accounts/work"));
                s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms() - 10_000));
            });
            let started = std::time::Instant::now();
            w.fail_on_account_question("c1", "t1", "ab12cd34", None)
                .await;
            assert!(
                started.elapsed() < Duration::from_millis(ENDED_CHECK_MS + 10_000),
                "{:?}",
                started.elapsed()
            );
            let reason = crate::cli::worker::tests_support::calls(&w)
                .into_iter()
                .find(|(f, _)| f == "harness::turn::report")
                .map(|(_, p)| p["reason"].as_str().unwrap_or_default().to_string())
                .unwrap();
            assert!(reason.contains(says), "{reason}");
            for never in ["/login", "claude attach", "CLAUDE_CONFIG_DIR"] {
                assert!(!reason.contains(never), "{reason}");
            }
            if says.contains("could not be stopped") {
                assert!(
                    reason.contains("Claude Code accounts in the iii app or the ADE"),
                    "{reason}"
                );
            }
            w.stop();
        }
    }

    // Prevents: a turn left running for good on a question the worker does
    // not answer (a folder the conversation left).
    #[tokio::test]
    async fn a_turn_held_by_a_question_not_the_workers_fails_and_stops_the_session() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = fake_worker(root);
        w.with("c1", |s| {
            s.config_dir = Some(root.join("accounts/work"));
            s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms() - 10_000));
        });
        assert!(w.held_by_account_question("c1", "ab12cd34").await);
        w.liveness().await;
        let reports = crate::cli::worker::tests_support::turn_reports(&w);
        assert_eq!(reports, [("t1".to_string(), "failed".to_string())]);
        let reason = crate::cli::worker::tests_support::calls(&w)
            .into_iter()
            .find(|(f, _)| f == "harness::turn::report")
            .map(|(_, p)| p.to_string())
            .unwrap();
        assert!(reason.contains("runs on another account now"), "{reason}");
        assert!(reason.contains("send it again"), "{reason}");
        // The session that holds the message stopped: it never runs ahead
        // of the next one, which starts where the account runs.
        let work = root.join("accounts/work");
        assert!(
            calls(root)
                .iter()
                .any(|c| c == &format!("{} stop ab12cd34", work.display())),
            "{:?}",
            calls(root)
        );
        assert!(!root.join("copied").exists());
        w.stop();
    }

    // Prevents: a copy whose id the daemon listed late followed by no one:
    // the mirror read a transcript no one wrote, and hooks, the stream and
    // the signer found no conversation.
    #[tokio::test]
    async fn a_copys_id_is_taken_from_the_first_hook_or_listing_that_names_it() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = fake_worker(root);
        // A known id is its conversation's.
        assert_eq!(w.conversation_of_claude("u1", None).as_deref(), Some("c1"));
        // An unknown one is nobody's while no copy is on its way.
        assert_eq!(w.conversation_of_claude("u9", Some("/home/dev/app")), None);
        // A hook from the copy, in the conversation's folder.
        w.with("c1", |s| s.copy_pending = true);
        assert_eq!(w.conversation_of_claude("u9", Some("/elsewhere")), None);
        assert_eq!(
            w.conversation_of_claude("u9", Some("/home/dev/app"))
                .as_deref(),
            Some("c1")
        );
        let (claude, pending, offset) = w
            .with("c1", |s| {
                (s.claude_session_id.clone(), s.copy_pending, s.offset)
            })
            .unwrap();
        assert_eq!(claude.as_deref(), Some("u9"));
        assert!(!pending);
        assert_eq!(offset, 0);
        assert_eq!(w.terminals().answered, ["u1"]);
        // Two copies on their way: an id without a folder says nothing.
        let mut other = crate::cli::sess::Sess::new("c2", "/home/dev/app");
        other.copy_pending = true;
        w.world().sessions.insert("c2".into(), other);
        w.with("c1", |s| s.copy_pending = true);
        assert_eq!(w.conversation_of_claude("u7", None), None);
        w.world().sessions.remove("c2");
        // The listing, for a turn whose prompt has not shown.
        w.with("c1", |s| {
            s.claude_session_id = Some("u1".into());
            s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms() - 10_000));
        });
        std::fs::write(root.join("resumed"), "").unwrap();
        std::fs::write(root.join("copied"), "").unwrap();
        w.attach("c1", "ab12cd34").await.unwrap();
        w.liveness().await;
        assert_eq!(
            w.with("c1", |s| s.claude_session_id.clone())
                .flatten()
                .as_deref(),
            Some("u2")
        );
        assert_eq!(w.with("c1", |s| s.copy_pending), Some(false));
        w.stop();
    }

    // Prevents: a question in a folder the conversation left answered with
    // a copy to the wrong account.
    #[tokio::test]
    async fn a_question_in_a_folder_the_conversation_left_is_left_alone() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = fake_worker(root);
        // The session runs in an account's folder; the conversation follows
        // the global account now.
        w.with("c1", |s| s.config_dir = Some(root.join("accounts/work")));
        assert!(w.held_by_account_question("c1", "ab12cd34").await);
        let pane = w.pane("c1").expect("attached");
        assert!(!w.settle_account_question("c1", &pane, None).await.unwrap());
        assert!(!root.join("copied").exists());
        assert!(pane::account_question(&pane.screen()).is_some());
        assert_eq!(
            w.with("c1", |s| s.claude_session_id.clone())
                .flatten()
                .as_deref(),
            Some("u1")
        );
        assert!(crate::cli::worker::tests_support::notices(&w).is_empty());
        w.stop();
    }

    // Prevents: a turn the Chat stopped while its account's folder was
    // asked still claiming the copy, and typing its keys into Claude Code's
    // account question (PR #2313 review).
    #[tokio::test]
    async fn a_turn_stopped_while_its_account_folder_is_asked_copies_nothing() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let work = root.join("accounts/work");
        type During = std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>;
        let during: Arc<During> = Arc::default();
        let (hook, dir) = (during.clone(), work.clone());
        let engine = crate::accounts::testing::FakeEngine::new(move |function_id, _| {
            assert_eq!(function_id, crate::accounts::ACCOUNTS_LIST_FN);
            if let Some(hook) = hook.lock().unwrap().take() {
                hook();
            }
            Ok(serde_json::json!({ "global": "personal", "accounts": [
                { "id": "work", "name": "Work", "dir": dir, "signed_in": true },
            ] }))
        });
        let w = fake_worker_on(root, &account_question_script(root), engine);
        // Its turn runs on the account `work`, in that account's folder.
        w.with("c1", |s| {
            s.account = Some(crate::cli::accounts::SessAccount {
                id: "work".into(),
                source: "session".into(),
            });
            s.config_dir = Some(work.clone());
            s.turn = Some(crate::cli::sess::Turn::new(
                "t1",
                crate::cli::util::now_ms(),
            ));
        });
        assert!(w.held_by_account_question("c1", "ab12cd34").await);
        let pane = w.pane("c1").expect("attached");
        // The Chat stops it while tmux says where the account runs.
        let weak = Arc::downgrade(&w);
        *during.lock().unwrap() = Some(Box::new(move || {
            if let Some(w) = weak.upgrade() {
                w.with("c1", |s| s.turn.as_mut().unwrap().stopping = true);
            }
        }));
        let settled = w.settle_account_question("c1", &pane, Some("t1")).await;
        assert!(settled.is_err(), "{settled:?}");
        // The question as it was: no key typed, no copy claimed.
        assert!(!root.join("copied").exists(), "{:?}", calls(root));
        assert!(!calls(root).iter().any(|c| c.starts_with("chose")));
        assert!(pane::account_question(&pane.screen()).is_some());
        assert_eq!(w.with("c1", |s| s.copy_pending), Some(false));
        w.stop();
    }
}
