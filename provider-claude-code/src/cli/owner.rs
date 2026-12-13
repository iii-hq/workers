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
//! runs there. A question shown in a folder the conversation no longer wants
//! is left alone: the session never started anything, so it is not busy,
//! and the turn moves it to the account's folder instead (`ensure_claude`).
//! Nothing is ever typed into the question: its Enter would choose
//! "Exit Claude Code", which leaves the session for the agents list.

use std::sync::Arc;
use std::time::Duration;

use crate::cli::bg;
use crate::cli::pane::{self, AccountQuestion, Pane};
use crate::cli::util::now_ms;
use crate::cli::worker::Worker;

/// How long answering both questions may take.
const ANSWER_BUDGET_MS: u64 = if cfg!(test) { 8_000 } else { 20_000 };
/// How long the worker waits for the daemon to list the copy's session id.
const COPY_LISTED_MS: u64 = if cfg!(test) { 2_000 } else { 10_000 };
/// How long a client attached anew may take to draw the session.
const DRAW_MS: u64 = if cfg!(test) { 1_500 } else { 3_000 };
/// The pause after a key, for Claude Code to draw the dialog again.
const KEY_PAUSE_MS: u64 = 250;

const DOWN: &[u8] = b"\x1b[B";
const UP: &[u8] = b"\x1b[A";

impl Worker {
    /// Answers the account question `pane` shows, if any, when the session
    /// runs in the folder of the conversation's account: copies the
    /// conversation to that account, continues, and follows the copy.
    /// `Ok(true)` once it answered; `Ok(false)` when no question shows, or
    /// it is not this folder's to answer.
    pub async fn settle_account_question(
        self: &Arc<Self>,
        id: &str,
        pane: &Pane,
    ) -> Result<bool, String> {
        let Some(question) = pane::account_question(&pane.screen()) else {
            return Ok(false);
        };
        let wanted = self.account_folder(id).await?;
        let Some((folder, old, bg_id)) = self.with(id, |s| {
            (
                s.config_dir.clone(),
                s.claude_session_id.clone(),
                s.bg.clone(),
            )
        }) else {
            return Err("conversation gone".into());
        };
        if folder != wanted || bg_id.as_deref() != Some(pane.id.as_str()) {
            return Ok(false);
        }
        let account = question.account().map(str::to_string);
        tracing::info!(session = %id, account = ?account, "Claude Code asks whether to copy the conversation to the folder's account; copying it");
        answer(pane).await?;
        let config = self.claude_config(id);
        let new = copy_session_id(&config, &pane.id, old.as_deref()).await;
        let copied = new.as_ref().is_some_and(|new| Some(new) != old.as_ref());
        self.with(id, |s| {
            if let Some(new) = new.clone().filter(|_| copied) {
                // The copy's transcript starts with the conversation so far:
                // read from its start, skipping what was handled.
                s.claude_session_id = Some(new);
                s.offset = 0;
                s.partial.clear();
                s.tail_bytes = None;
                s.floor = s.last_ts.clone();
            }
        });
        if copied {
            self.save_state();
        }
        tracing::info!(session = %id, old = ?old, new = ?new, copied, "Claude Code continues the conversation as the folder's account");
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

    /// [`Self::settle_account_question`] outside a launch (after the message
    /// was typed, or from `liveness`): holds the conversation's launch lock
    /// meanwhile. `None` when a launch or another answer holds it, or no
    /// terminal is attached.
    pub async fn settle_account_question_now(
        self: &Arc<Self>,
        id: &str,
    ) -> Option<Result<bool, String>> {
        let launching = self.with(id, |s| s.launching.clone())?;
        let _launching = launching.try_lock().ok()?;
        let pane = self.pane(id)?;
        let settled = self.settle_account_question(id, &pane).await;
        if let Err(reason) = &settled {
            tracing::warn!(session = %id, %reason, "answering Claude Code's account question failed");
        }
        Some(settled)
    }

    /// Watches the terminal a moment after the message of `turn_id` was
    /// typed: the account question shows once Claude Code takes the first
    /// message. A question the worker could not answer fails the turn, which
    /// says how to answer it.
    pub async fn watch_account_question(self: &Arc<Self>, id: &str, turn_id: &str) {
        let until = now_ms() + if cfg!(test) { 1_500 } else { 6_000 };
        while now_ms() < until {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let Some(pane) = self.pane(id) else {
                return;
            };
            if pane::account_question(&pane.screen()).is_some() {
                if let Some(Err(reason)) = self.settle_account_question_now(id).await {
                    self.fail_on_account_question(id, turn_id, &pane.id, Some(&reason))
                        .await;
                }
                return;
            }
        }
    }

    /// Ends the turn `turn_id`, held by an account question the worker did
    /// not answer (`reason`: why), saying how to answer it.
    pub async fn fail_on_account_question(
        self: &Arc<Self>,
        id: &str,
        turn_id: &str,
        bg: &str,
        reason: Option<&str>,
    ) {
        let attach = crate::cli::folder::attach_command(
            self.claude_config(id).config_dir_env.as_deref(),
            bg,
        );
        let why = reason.map(|r| format!(" ({r})")).unwrap_or_default();
        self.end_turn_of(
            id,
            Some(turn_id),
            "failed",
            serde_json::json!({
                "reason": format!(
                    "Another account started this conversation in Claude Code, and Claude Code asks whether to copy it to the account it runs as now; the Chat could not answer{why}. Answer it in its terminal ({attach}), or choose the account that started it."
                ),
                "error_kind": "agent_exited",
            }),
            false,
        )
        .await;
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

/// Chooses "Copy to … and continue", then "Continue", reading the dialog
/// between keys, until neither question shows.
async fn answer(pane: &Pane) -> Result<(), String> {
    let until = now_ms() + ANSWER_BUDGET_MS;
    loop {
        if !pane.alive() {
            return Err("the session's terminal closed".into());
        }
        let shown = pane::account_question(&pane.screen());
        match &shown {
            None => return Ok(()),
            Some(AccountQuestion::Belongs { .. }) => choose(pane, "Copy to", DOWN, 2).await?,
            Some(AccountQuestion::Copy { .. }) => choose(pane, "Continue", UP, 1).await?,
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

/// Moves the dialog's selection with `key` to the option that starts with
/// `option`, then presses Enter. A selection that cannot be read gets the
/// `presses` Claude Code 2.1.346 needs from where it starts.
async fn choose(pane: &Pane, option: &str, key: &[u8], presses: usize) -> Result<(), String> {
    let write = |bytes: &[u8]| pane.write(bytes).map_err(|e| e.to_string());
    for _ in 0..6 {
        let selected = pane::open_dialog(&pane.screen())
            .as_deref()
            .and_then(pane::selected_option);
        match selected {
            Some(s) if s.starts_with(option) => return write(b"\r"),
            Some(_) => {
                write(key)?;
                tokio::time::sleep(Duration::from_millis(KEY_PAUSE_MS)).await;
            }
            None => {
                for _ in 0..presses {
                    write(key)?;
                    tokio::time::sleep(Duration::from_millis(KEY_PAUSE_MS)).await;
                }
                return write(b"\r");
            }
        }
    }
    Err(format!("the option \"{option}\" could not be chosen"))
}

/// The Claude session id the daemon lists for `bg` once the copy runs: a
/// new one, or `old` when the session keeps its id (or the listing never
/// shows another in time).
async fn copy_session_id(
    config: &crate::cli::config::Config,
    bg: &str,
    old: Option<&str>,
) -> Option<String> {
    let until = now_ms() + COPY_LISTED_MS;
    let mut last = None;
    loop {
        if let Ok(Some(row)) = bg::find(config, bg).await {
            last = row.session_id.clone();
            if last.is_some() && last.as_deref() != old {
                return last;
            }
        }
        if now_ms() >= until {
            return last.or_else(|| old.map(str::to_string));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// A `claude` whose `attach` draws the account question in a raw
    /// terminal and follows the keys like Claude Code 2.1.346, then the
    /// prompt; `agents` lists the session under `u1` until the copy ran,
    /// then under `u2`.
    fn fake_worker(root: &Path) -> Arc<Worker> {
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
  if [ -e '{root}/resumed' ]; then printf '⏺ hi\r\n──\r\n❯ \r\n──\r\n? for shortcuts\r\n'; sleep 5; exit 0; fi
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
        printf '\033[2J\033[H⏺ hi\r\n──\r\n❯ \r\n──\r\n? for shortcuts\r\n'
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
        fake_worker_with(root, &script)
    }

    /// A worker whose `claude` is `script`, following conversation `c1`
    /// (background session `ab12cd34`, Claude session `u1`).
    fn fake_worker_with(root: &Path, script: &str) -> Arc<Worker> {
        use std::os::unix::fs::PermissionsExt;
        let bin = root.join("claude");
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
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
        };
        std::fs::create_dir_all(&config.state_dir).unwrap();
        let engine = crate::accounts::testing::FakeEngine::new(|id, _| panic!("unexpected {id}"));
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

    fn calls(root: &Path) -> Vec<String> {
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
        assert!(w.settle_account_question("c1", &pane).await.unwrap());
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
            });
        });
        let want = crate::cli::sess::Want {
            model: None,
            effort: None,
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
            })
        });
        let want = crate::cli::sess::Want {
            model: None,
            effort: None,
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

    // Prevents: a turn left running for good on a question the worker does
    // not answer (a folder the conversation left).
    #[tokio::test]
    async fn a_turn_held_by_a_question_left_unanswered_fails_saying_how_to_answer() {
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
        assert!(
            reason.contains("Answer it in its terminal (env CLAUDE_CONFIG_DIR="),
            "{reason}"
        );
        assert!(!root.join("copied").exists());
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
        assert!(!w.settle_account_question("c1", &pane).await.unwrap());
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
}
