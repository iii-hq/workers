//! Permission answers Claude Code does not take from its hook.
//!
//! The answer to a permission card goes back to Claude Code through its
//! `PermissionRequest` hook. Claude Code 2.1.346 does not take it for a tool
//! that asks the person each time, such as claude-artifacts'
//! `read_all_comments` (it reads what other people wrote): its dialog stays
//! open in the terminal and the turn waits on it for good. The worker then
//! answers the dialog itself with the person's choice from the Chat, never
//! without one, and says so; when it cannot, it says how to answer in the
//! terminal. A denial chosen in the terminal stops Claude Code where it is,
//! so the words the person wrote with it go to the conversation as their
//! next message.

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use crate::cli::ask::PermissionChoice;
use crate::cli::config::NS;
use crate::cli::owner::{DOWN, DRAW_MS, UP, choose};
use crate::cli::pane::{self, Pane};
use crate::cli::util::now_ms;
use crate::cli::worker::Worker;

/// How long Claude Code may take to close its dialog once the hook answered.
const TAKEN_MS: u64 = if cfg!(test) { 600 } else { 2_500 };
/// How long the answer waits for a launch, or another answer, to finish.
const LOCK_MS: u64 = if cfg!(test) { 1_000 } else { 10_000 };

impl Worker {
    /// After the answer `choice` to the permission card `question` for
    /// `tool` (`label`: what it does) went back to Claude Code through its
    /// hook: when the terminal still asks about `tool` once Claude Code had
    /// time to take it, the same dialog all along and no other card waiting,
    /// answers the dialog with the same choice.
    pub async fn relay_permission(
        self: &Arc<Self>,
        id: &str,
        question: &str,
        tool: &str,
        label: &str,
        choice: PermissionChoice,
    ) {
        let Some(pane) = self.pane(id) else {
            return;
        };
        let Some(dialog) = self.still_asked(id, &pane, tool).await else {
            return;
        };
        let Some(launching) = self.with(id, |s| s.launching.clone()) else {
            return;
        };
        let Ok(_launching) =
            tokio::time::timeout(Duration::from_millis(LOCK_MS), launching.lock_owned()).await
        else {
            self.permission_left(id, label, " (the session was busy)")
                .await;
            return;
        };
        if asked(&pane).as_deref() != Some(header(&dialog)) {
            // Answered meanwhile (in the terminal, say).
            return;
        }
        tracing::info!(session = %id, %tool, "Claude Code did not take the Chat's permission answer from its hook; answering its dialog");
        let allow = matches!(choice, PermissionChoice::Allow);
        let answered = if allow {
            choose(&pane, "Yes", |o| o == "Yes", UP).await
        } else {
            choose(&pane, "No", |o| o.starts_with("No"), DOWN).await
        };
        let closed = answered.is_ok() && closes(&pane, header(&dialog)).await;
        drop(_launching);
        if !closed {
            let why = answered
                .err()
                .map(|e| format!(" ({e})"))
                .unwrap_or_default();
            self.permission_left(id, label, &why).await;
            return;
        }
        let what = if allow { "allowed" } else { "denied" };
        self.notice(
            id,
            &format!(
                "Claude Code takes the answer for {label} only in its terminal, so the Chat answered there: {what}."
            ),
        )
        .await;
        if let PermissionChoice::Deny {
            message: Some(words),
        } = choice
        {
            // A denial in the terminal stops Claude Code: the person's words
            // are their next message.
            let sent = self
                .call(
                    "harness::send",
                    json!({
                        "harness": NS,
                        "session_id": id,
                        "message": words,
                        "idempotency_key": format!("cc_deny_{question}"),
                    }),
                    30_000,
                )
                .await;
            if let Err(error) = sent {
                tracing::warn!(%error, session = %id, "sending the words of a denial failed");
            }
        }
    }

    /// The permission dialog about `tool` the terminal still shows once
    /// Claude Code had time to take the hook's answer: the same all along,
    /// with no card waiting (a dialog drawn after has a card of its own).
    async fn still_asked(&self, id: &str, pane: &Pane, tool: &str) -> Option<String> {
        let since = now_ms();
        let mut first: Option<String> = None;
        loop {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let dialog = pane::permission_dialog(&pane.screen())?;
            if !pane::dialog_names_tool(&dialog, tool) {
                return None;
            }
            match &first {
                None => first = Some(dialog),
                Some(seen) if *seen != dialog => return None,
                Some(_) => {}
            }
            if self.with(id, |s| s.asks.is_empty()) != Some(true) {
                return None;
            }
            if now_ms().saturating_sub(since) >= TAKEN_MS {
                return first;
            }
        }
    }

    /// Says in the Chat that Claude Code still asks in its terminal for
    /// permission (`label`), and how to answer there.
    async fn permission_left(&self, id: &str, label: &str, why: &str) {
        let config = self.claude_config(id);
        let attach = self
            .with(id, |s| s.bg.clone())
            .flatten()
            .map(|bg| crate::cli::folder::attach_command(config.config_dir_env.as_deref(), &bg))
            .unwrap_or_else(|| "claude attach".into());
        tracing::warn!(session = %id, %why, "Claude Code still asks for permission in its terminal");
        self.notice(
            id,
            &format!(
                "Claude Code still asks for permission in its terminal ({label}) and did not take the Chat's answer{why}. Answer it there: {attach}"
            ),
        )
        .await;
    }
}

/// A permission dialog without its options: what it asks about, wherever
/// its selection stands.
fn header(dialog: &str) -> &str {
    dialog
        .find("\nDo you want")
        .map_or(dialog, |at| &dialog[..at])
}

/// The header of the permission dialog `pane` shows, if any.
fn asked(pane: &Pane) -> Option<String> {
    pane::permission_dialog(&pane.screen()).map(|d| header(&d).to_string())
}

/// Whether the dialog asking `asking` (its header) closes once answered.
async fn closes(pane: &Pane, asking: &str) -> bool {
    let until = now_ms() + DRAW_MS;
    loop {
        if asked(pane).as_deref() != Some(asking) {
            return true;
        }
        if now_ms() >= until {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::owner::tests::{calls, fake_worker_with};
    use std::path::Path;

    const TOOL: &str = "mcp__claude-artifacts__read_all_comments";

    /// A worker whose `claude attach` draws a permission dialog about the
    /// tool named in `held` (none without it) in a raw terminal, with two
    /// options ("three": three, as for a command), and follows the keys.
    fn worker(root: &Path) -> Arc<Worker> {
        let script = format!(
            r#"#!/bin/bash
echo "${{CLAUDE_CONFIG_DIR:--}} $*" >> '{calls}'
case "$1" in
agents) echo '[{{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"waiting","waitingFor":"permission prompt","state":"blocked"}}]' ;;
attach)
  stty raw -echo 2>/dev/null
  prompt() {{ printf '\033[2J\033[H⏺ done\r\n──\r\n❯ \r\n──\r\n? for shortcuts\r\n'; }}
  if [ ! -e '{root}/held' ]; then prompt; sleep 5; exit 0; fi
  if [ -e '{root}/three' ]; then n=3; else n=2; fi
  tool=$(cat '{root}/held')
  opt() {{
    if [ $n = 3 ]; then
      case $1 in 0) echo 'Yes';; 1) echo "Yes, and don't ask again for demo commands";; 2) echo 'No, and tell Claude what to do differently (esc)';; esac
    else
      case $1 in 0) echo 'Yes';; 1) echo 'No';; esac
    fi
  }}
  draw() {{
    printf '\033[2J\033[H● Calling…\r\n────────────────────────────────────────\r\n Tool use\r\n %s\r\n\r\n Do you want to proceed?\r\n' "$tool"
    i=0
    while [ $i -lt $n ]; do
      if [ $i = $1 ]; then printf ' ❯ %s. %s\r\n' $((i+1)) "$(opt $i)"; else printf '   %s. %s\r\n' $((i+1)) "$(opt $i)"; fi
      i=$((i+1))
    done
    printf '\r\n tab to amend · esc to cancel\r\n'
  }}
  sel=0; draw 0
  while IFS= read -rsn1 k; do
    if [ "$k" = $'\033' ]; then
      read -rsn2 rest
      case "$rest" in '[B') [ $sel -lt $((n-1)) ] && sel=$((sel+1));; '[A') [ $sel -gt 0 ] && sel=$((sel-1));; esac
    elif [ -z "$k" ] || [ "$k" = $'\r' ]; then
      echo "chose $(opt $sel)" >> '{calls}'; rm -f '{root}/held'; prompt; sleep 5; exit 0
    fi
    draw $sel
  done
  ;;
esac
"#,
            calls = root.join("calls").display(),
            root = root.display(),
        );
        fake_worker_with(root, &script)
    }

    async fn attached(w: &Arc<Worker>) {
        let pane = w.attach("c1", "ab12cd34").await.unwrap();
        let until = now_ms() + 3_000;
        while now_ms() < until
            && pane::open_dialog(&pane.screen()).is_none()
            && !pane::shows_prompt(&pane.screen())
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn chose(root: &Path) -> Vec<String> {
        calls(root)
            .into_iter()
            .filter(|c| c.starts_with("chose"))
            .collect()
    }

    // Prevents: an Allow from the Chat that Claude Code did not take from
    // its hook leaving the turn waiting on its terminal for good (the Easy
    // Ponto conversation's read_all_comments, 2026-12-13).
    #[tokio::test]
    async fn an_answer_claude_code_did_not_take_is_given_in_its_terminal() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(
            root.join("held"),
            "Claude Artifacts — Read All Comments Tool: (MCP)",
        )
        .unwrap();
        attached(&w).await;
        w.relay_permission(
            "c1",
            "cc_p_1",
            TOOL,
            "Read all comments",
            PermissionChoice::Allow,
        )
        .await;
        assert_eq!(chose(root), ["chose Yes"]);
        let notices = crate::cli::worker::tests_support::notices(&w);
        assert!(
            notices
                .iter()
                .any(|n| n.contains("only in its terminal, so the Chat answered there: allowed")),
            "{notices:?}"
        );
        w.stop();
    }

    // Prevents: a denial chosen as "don't ask again", or its words lost.
    #[tokio::test]
    async fn a_denial_is_no_and_its_words_are_the_next_message() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(
            root.join("held"),
            "Claude Artifacts — Read All Comments Tool: (MCP)",
        )
        .unwrap();
        std::fs::write(root.join("three"), "").unwrap();
        attached(&w).await;
        let choice = PermissionChoice::Deny {
            message: Some("Use the summary instead".into()),
        };
        w.relay_permission("c1", "cc_p_2", TOOL, "Read all comments", choice)
            .await;
        assert_eq!(
            chose(root),
            ["chose No, and tell Claude what to do differently (esc)"],
            "{:?} {:?}",
            crate::cli::worker::tests_support::notices(&w),
            w.pane("c1").map(|p| p.screen())
        );
        let sent: Vec<_> = crate::cli::worker::tests_support::calls(&w)
            .into_iter()
            .filter(|(f, _)| f == "harness::send")
            .collect();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(sent[0].1["message"], "Use the summary instead");
        assert_eq!(sent[0].1["idempotency_key"], "cc_deny_cc_p_2");
        w.stop();
    }

    // Prevents: keys typed into a terminal that took the hook's answer, into
    // a dialog about another tool, or into one that has its own card.
    #[tokio::test]
    async fn only_the_same_dialog_left_open_is_answered() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        // Claude Code took the answer: no dialog.
        let w = worker(root);
        attached(&w).await;
        w.relay_permission(
            "c1",
            "cc_p_3",
            TOOL,
            "Read all comments",
            PermissionChoice::Allow,
        )
        .await;
        w.stop();
        // A dialog about another tool.
        let w = worker(root);
        std::fs::write(root.join("held"), "Bash command").unwrap();
        attached(&w).await;
        w.relay_permission(
            "c1",
            "cc_p_4",
            TOOL,
            "Read all comments",
            PermissionChoice::Allow,
        )
        .await;
        w.stop();
        // Another card waits: that dialog is its own.
        let w = worker(root);
        std::fs::write(
            root.join("held"),
            "Claude Artifacts — Read All Comments Tool: (MCP)",
        )
        .unwrap();
        attached(&w).await;
        let (tx, _rx) = tokio::sync::oneshot::channel();
        w.with("c1", |s| {
            s.asks.push((
                "cc_p_next".into(),
                crate::cli::sess::Pending {
                    request: serde_json::json!({}),
                    tx: Some(tx),
                },
            ))
        });
        w.relay_permission(
            "c1",
            "cc_p_5",
            TOOL,
            "Read all comments",
            PermissionChoice::Allow,
        )
        .await;
        assert!(chose(root).is_empty(), "{:?}", calls(root));
        assert!(crate::cli::worker::tests_support::notices(&w).is_empty());
        w.stop();
    }
}
