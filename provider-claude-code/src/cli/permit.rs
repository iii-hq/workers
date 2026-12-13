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

use iii_sdk::Error;
use serde_json::{Value, json};

use crate::cli::cards::{InFlight, TERM_PREFIX, WITHDRAW_HOOK_GONE, WITHDRAW_IN_TERMINAL};
use crate::cli::config::NS;
use crate::cli::owner::{DOWN, DRAW_MS, UP, choose};
use crate::cli::pane::{self, Pane};
use crate::cli::permission::Decision;
use crate::cli::sess::FailedRelay;
use crate::cli::util::{now_ms, random_hex};
use crate::cli::worker::Worker;

/// How long Claude Code may take to close its dialog once the hook answered.
const TAKEN_MS: u64 = if cfg!(test) { 600 } else { 2_500 };
/// How long the answer waits for a launch, or another answer, to finish.
const LOCK_MS: u64 = if cfg!(test) { 1_000 } else { 10_000 };
/// How long a dialog no card is about shows before a terminal card opens.
pub const TERM_AFTER_MS: u64 = if cfg!(test) { 300 } else { 3_000 };
/// How often a waiting permission card looks at the terminal.
const WATCH_MS: u64 = if cfg!(test) { 100 } else { 400 };
/// The most a relay's `attach` takes (harness H28).
pub const ATTACH_MAX: usize = 512;
/// Failed relays kept per conversation.
const FAILED_KEPT: usize = 8;

/// A relay state's outcome: `applied` with what Claude Code did, or
/// `failed` with why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Relayed {
    Applied(String),
    Failed(String),
}

/// `command` as a relay's `attach`: one line, no control characters, at
/// most [`ATTACH_MAX`] bytes (None when it does not fit whole).
pub fn attach_line(command: &str) -> Option<String> {
    let line: String = command
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let line = line.trim().to_string();
    (!line.is_empty() && line.len() <= ATTACH_MAX).then_some(line)
}

/// What the terminal shows once a permission dialog closed: `denied` when
/// Claude Code says the call did not run, else `allowed`.
fn terminal_outcome(screen: &str) -> &'static str {
    let tail: Vec<&str> = screen
        .lines()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .take(16)
        .collect();
    let denied = tail.iter().any(|l| {
        l.contains("Interrupted")
            || l.contains("What should Claude do instead")
            || l.contains("Did not run")
            || l.contains("doesn't want to proceed")
    });
    if denied { "denied" } else { "allowed" }
}

impl Worker {
    /// The attach command of the conversation's session, as a relay sends it.
    fn attach_of(&self, id: &str) -> Option<String> {
        let config = self.claude_config(id);
        let bg = self.with(id, |s| s.bg.clone()).flatten()?;
        attach_line(&crate::cli::folder::attach_command(
            config.config_dir_env.as_deref(),
            &bg,
        ))
    }

    /// `harness::ask::relay` (H28), from the connection that registered
    /// `<ns>::harness::answer`.
    pub async fn relay_state(
        &self,
        id: &str,
        question: &str,
        state: &str,
        choice: &str,
        attach: Option<&str>,
        detail: Option<&str>,
    ) {
        let mut payload =
            json!({ "session_id": id, "question_id": question, "state": state, "choice": choice });
        if let Some(attach) = attach {
            payload["attach"] = json!(attach);
        }
        if let Some(detail) = detail {
            payload["detail"] = json!(crate::cli::js::clip(detail, 1_000));
        }
        if let Err(error) = self.call("harness::ask::relay", payload, 10_000).await {
            tracing::warn!(%error, %question, %state, "harness::ask::relay failed");
        }
    }

    /// After the answer `decision` to the permission card `question` for
    /// `tool` (`label`: its plain line) went back to Claude Code through its
    /// hook: reports `applying`, then `applied` once Claude Code took it, or
    /// answers its dialog with the same choice when the terminal still asks
    /// about `tool` once Claude Code had time to take it (the same dialog all
    /// along and no other card waiting), and reports `applied` or, when that
    /// fails, `failed` with the attach command. Never leaves `applying`.
    pub async fn relay_permission(
        self: &Arc<Self>,
        id: &str,
        question: &str,
        tool: &str,
        label: &str,
        decision: Decision,
    ) -> Relayed {
        let _flight = InFlight::new(self, id);
        let choice = decision.choice();
        self.relay_state(id, question, "applying", &choice, None, None)
            .await;
        let outcome = self
            .give_in_terminal(id, question, tool, label, &decision)
            .await;
        match &outcome {
            Relayed::Applied(detail) => {
                self.with(id, |s| s.failed_relays.retain(|f| f.question != question));
                self.relay_state(id, question, "applied", &choice, None, Some(detail))
                    .await;
            }
            Relayed::Failed(why) => {
                let attach = self.attach_of(id);
                self.with(id, |s| {
                    s.failed_relays.retain(|f| f.question != question);
                    s.failed_relays.push(FailedRelay {
                        question: question.to_string(),
                        tool: tool.to_string(),
                        label: label.to_string(),
                        decision: decision.clone(),
                    });
                    if s.failed_relays.len() > FAILED_KEPT {
                        s.failed_relays.remove(0);
                    }
                });
                self.relay_state(
                    id,
                    question,
                    "failed",
                    &choice,
                    attach.as_deref(),
                    Some(why),
                )
                .await;
                self.permission_left(id, question, label, &format!(" ({why})"), attach.as_deref())
                    .await;
            }
        }
        outcome
    }

    async fn give_in_terminal(
        self: &Arc<Self>,
        id: &str,
        question: &str,
        tool: &str,
        label: &str,
        decision: &Decision,
    ) -> Relayed {
        let taken = || Relayed::Applied(decision.detail().to_string());
        let Some(pane) = self.pane(id) else {
            return taken();
        };
        let Some(dialog) = self.still_asked(id, &pane, tool).await else {
            return taken();
        };
        let Some(launching) = self.with(id, |s| s.launching.clone()) else {
            return Relayed::Failed("the conversation is gone".into());
        };
        let Ok(_launching) =
            tokio::time::timeout(Duration::from_millis(LOCK_MS), launching.lock_owned()).await
        else {
            return Relayed::Failed("the session was busy".into());
        };
        if asked(&pane).as_deref() != Some(header(&dialog)) {
            // Answered meanwhile (in the terminal, say).
            return Relayed::Applied(WITHDRAW_IN_TERMINAL.into());
        }
        tracing::info!(session = %id, %tool, "Claude Code did not take the Chat's permission answer from its hook; answering its dialog");
        let allow = decision.allows();
        let answered = if allow {
            choose(&pane, "Yes", |o| o == "Yes", UP).await
        } else {
            choose(&pane, "No", |o| o.starts_with("No"), DOWN).await
        };
        let closed = answered.is_ok() && closes(&pane, header(&dialog)).await;
        drop(_launching);
        if !closed {
            return Relayed::Failed(
                answered
                    .err()
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "its dialog did not close".into()),
            );
        }
        let what = decision.detail();
        self.notice_about(
            id,
            &format!(
                "Claude Code takes the answer for {label} only in its terminal, so the Chat answered there: {what}."
            ),
            Some(question),
        )
        .await;
        if let Decision::Deny {
            message: Some(words),
        } = decision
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
        taken()
    }

    /// `claude-code::permissions::retry-relay`: gives a failed answer in
    /// the terminal again (the card's Try again).
    pub async fn retry_relay(self: &Arc<Self>, id: &str, question: &str) -> Result<Value, Error> {
        let failed = self
            .with(id, |s| {
                s.failed_relays
                    .iter()
                    .find(|f| f.question == question)
                    .cloned()
            })
            .flatten()
            .ok_or_else(|| Error::Remote {
                code: "not_found".into(),
                message: format!("No answer to {question} waits to be given in the terminal."),
                stacktrace: None,
            })?;
        let outcome = self
            .relay_permission(id, question, &failed.tool, &failed.label, failed.decision)
            .await;
        let state = match outcome {
            Relayed::Applied(_) => "applied",
            Relayed::Failed(_) => "failed",
        };
        Ok(json!({ "state": state }))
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

    /// While a permission card about `tool` waits: answers once the person
    /// answered Claude Code's own dialog in the terminal (it showed, then
    /// closed on two looks in a row), with what the terminal shows after.
    /// Pends for good otherwise.
    pub async fn answered_in_terminal(&self, id: &str, tool: &str) -> Option<&'static str> {
        let mut seen = false;
        let mut gone = 0;
        loop {
            tokio::time::sleep(Duration::from_millis(WATCH_MS)).await;
            let Some(pane) = self.pane(id) else {
                gone = 0;
                continue;
            };
            let screen = pane.screen();
            match pane::permission_dialog(&screen) {
                Some(dialog) if pane::dialog_names_tool(&dialog, tool) => {
                    seen = true;
                    gone = 0;
                }
                _ if seen => {
                    gone += 1;
                    if gone >= 2 {
                        return Some(terminal_outcome(&screen));
                    }
                }
                _ => {}
            }
        }
    }

    /// Says in the Chat that Claude Code still asks in its terminal for
    /// permission (`label`), and how to answer there.
    async fn permission_left(
        &self,
        id: &str,
        question: &str,
        label: &str,
        why: &str,
        attach: Option<&str>,
    ) {
        let attach = attach.unwrap_or("claude attach");
        tracing::warn!(session = %id, %why, "Claude Code still asks for permission in its terminal");
        self.notice_about(
            id,
            &format!(
                "Claude Code still asks for permission in its terminal ({label}) and did not take the Chat's answer{why}. Answer it there: {attach}"
            ),
            Some(question),
        )
        .await;
    }

    /// Terminal cards (D18), once a second: a dialog Claude Code shows with
    /// no card about it (no hook waits, no card, no launch, no account
    /// question), the same for [`TERM_AFTER_MS`], opens a `cc_term_` card;
    /// the dialog closing withdraws it (`answered_in_terminal`). Failed
    /// relays whose dialog closed are reported answered in the terminal.
    pub async fn terminal_tick(self: &Arc<Self>) {
        let ids: Vec<String> = {
            let w = self.world();
            w.sessions
                .values()
                .filter(|s| s.parent.is_none() && s.started)
                .map(|s| s.session_id.clone())
                .collect()
        };
        for id in ids {
            let Some(pane) = self.pane(&id) else {
                continue;
            };
            // A launch handles what its session shows, unless it only waits
            // for the prompt (a dialog there would fail it after 45 s).
            if self.with(&id, |s| !s.ready_wait && s.launching.try_lock().is_err()) != Some(false) {
                continue;
            }
            let screen = pane.screen();
            let dialog = pane::open_dialog(&screen);
            // Failed relays the person answered in the terminal meanwhile.
            if pane::permission_dialog(&screen).is_none() {
                let answered: Vec<FailedRelay> = self
                    .with(&id, |s| {
                        if s.hooks_in_flight > 0 {
                            return Vec::new();
                        }
                        std::mem::take(&mut s.failed_relays)
                    })
                    .unwrap_or_default();
                for failed in answered {
                    self.relay_state(
                        &id,
                        &failed.question,
                        "applied",
                        &failed.decision.choice(),
                        None,
                        Some(WITHDRAW_IN_TERMINAL),
                    )
                    .await;
                }
            }
            let term = self.with(&id, |s| s.term_card.clone()).flatten();
            if let Some((question, _)) = term {
                if dialog.is_none() {
                    self.with(&id, |s| s.term_card = None);
                    if self.settle_terminal(&id, &question) {
                        tracing::info!(%question, "the terminal dialog closed: terminal card withdrawn");
                        self.withdraw_card(&id, &question, WITHDRAW_IN_TERMINAL, None);
                        self.wake_after_terminal(&id);
                    }
                }
                continue;
            }
            let Some(dialog) = dialog else {
                self.with(&id, |s| s.dialog_since = None);
                continue;
            };
            let now = now_ms();
            let due = self
                .with(&id, |s| {
                    let quiet = s.hooks_in_flight == 0
                        && s.asks.is_empty()
                        && s.failed_relays.is_empty()
                        && pane::account_question(&screen).is_none();
                    if !quiet {
                        s.dialog_since = None;
                        return false;
                    }
                    match &s.dialog_since {
                        Some((at, seen)) if *seen == dialog => {
                            now.saturating_sub(*at) >= TERM_AFTER_MS
                        }
                        _ => {
                            s.dialog_since = Some((now, dialog.clone()));
                            false
                        }
                    }
                })
                .unwrap_or(false);
            if !due {
                continue;
            }
            let question = format!("{TERM_PREFIX}{}", random_hex(6));
            let reason = if pane::permission_dialog(&screen).is_some() {
                "permission prompt"
            } else {
                "dialog"
            };
            self.with(&id, |s| {
                s.term_card = Some((question.clone(), dialog.clone()));
                s.dialog_since = None;
            });
            tracing::info!(session = %id, %question, %reason, "Claude Code waits on a dialog with no card: terminal card");
            // A hook's card an earlier worker opened, whose hook did not ask
            // again: nothing answers it now, and the terminal card replaces it.
            if let Ok(list) = self
                .call("harness::ask::list", json!({ "session_id": id }), 10_000)
                .await
            {
                for orphan in crate::cli::cards::orphan_cards(&list) {
                    tracing::info!(question = %orphan, "withdrawing a card whose hook is gone");
                    self.withdraw_card(&id, &orphan, WITHDRAW_HOOK_GONE, None);
                }
            }
            let request = terminal_card(reason, self.attach_of(&id).as_deref(), &dialog);
            let me = self.clone();
            tokio::spawn(async move { me.run_terminal_card(&id, &question, request).await });
        }
    }

    /// Hands a terminal card's waiter nothing, once; true when it waited.
    fn settle_terminal(&self, id: &str, question: &str) -> bool {
        self.with(id, |s| {
            let at = s.asks.iter().position(|(q, _)| q == question)?;
            let (_, mut pending) = s.asks.remove(at);
            pending.tx.take().map(|tx| tx.send(None))
        })
        .flatten()
        .is_some()
    }

    async fn run_terminal_card(self: Arc<Self>, id: &str, question: &str, request: Value) {
        let answer = self
            .open_card(id, question, request, crate::cli::hooks::Abort::default())
            .await;
        self.with(id, |s| {
            if s.term_card.as_ref().is_some_and(|(q, _)| q == question) {
                s.term_card = None;
            }
        });
        let Some(answer) = answer.filter(|a| !a.cancelled) else {
            return;
        };
        let chosen = crate::cli::ask::chosen(&crate::cli::turns::card_answer_json(&answer))
            .map(str::to_string);
        if chosen.as_deref() == Some(TERM_STOP) {
            tracing::info!(session = %id, "terminal card: stopping the turn");
            if let Some(pane) = self.pane(id)
                && let Err(error) = pane.escape()
            {
                tracing::warn!(%error, "pressing Escape for a terminal card failed");
            }
        }
        // "Done": the next tick looks again, and opens a card again when the
        // dialog still waits.
    }
}

pub const TERM_DONE: &str = "Done";
pub const TERM_STOP: &str = "Stop the turn";

/// The card for a dialog Claude Code waits on with no card (contract §3).
pub fn terminal_card(reason: &str, attach: Option<&str>, dialog: &str) -> Value {
    let lines: Vec<String> = dialog
        .lines()
        .map(|l| {
            let clean: String = l.chars().filter(|c| !c.is_control()).collect();
            // Not the frame's borders at either end.
            clean
                .trim_matches(|c: char| c.is_whitespace() || ('\u{2500}'..='\u{257F}').contains(&c))
                .to_string()
        })
        // Not the frame's rules.
        .filter(|l| l.chars().any(char::is_alphanumeric))
        .take(6)
        .collect();
    json!({
        "questions": [{
            "header": "Terminal",
            "question": "Claude Code needs you in its terminal",
            "multi_select": false,
            "options": [
                { "label": TERM_DONE, "description": "I answered it there" },
                { "label": TERM_STOP, "description": "Claude Code stops where it is" },
            ],
        }],
        "about": { "class": "security", "why": crate::cli::js::clip(lines.first().map(String::as_str).unwrap_or("A dialog"), 200) },
        "terminal": {
            "v": 1,
            "reason": reason,
            "attach": attach,
            "dialog": lines.join("\n"),
        },
    })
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

    /// The relay states `w` reported: (state, choice, attach, detail).
    fn relays(w: &Worker) -> Vec<(String, String, Value, Value)> {
        crate::cli::worker::tests_support::calls(w)
            .into_iter()
            .filter(|(f, _)| f == "harness::ask::relay")
            .map(|(_, p)| {
                (
                    p["state"].as_str().unwrap_or_default().to_string(),
                    p["choice"].as_str().unwrap_or_default().to_string(),
                    p["attach"].clone(),
                    p["detail"].clone(),
                )
            })
            .collect()
    }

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
      if [ -e '{root}/stuck' ]; then echo "ignored $(opt $sel)" >> '{calls}'; draw $sel; continue; fi
      echo "chose $(opt $sel)" >> '{calls}'; rm -f '{root}/held'; o=$(opt $sel); prompt
      case "$o" in No*) printf '  ⎿  Interrupted · What should Claude do instead?\r\n' ;; esac
      sleep 5; exit 0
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
        let outcome = w
            .relay_permission(
                "c1",
                "cc_p_1",
                TOOL,
                "Read all comments",
                Decision::AllowOnce,
            )
            .await;
        assert_eq!(outcome, Relayed::Applied("allowed".into()));
        assert_eq!(chose(root), ["chose Yes"]);
        assert_eq!(
            relays(&w),
            [
                (
                    "applying".to_string(),
                    "Allow once".to_string(),
                    Value::Null,
                    Value::Null
                ),
                (
                    "applied".to_string(),
                    "Allow once".to_string(),
                    Value::Null,
                    json!("allowed")
                ),
            ]
        );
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
        let choice = Decision::Deny {
            message: Some("Use the summary instead".into()),
        };
        w.relay_permission("c1", "cc_p_2", TOOL, "Read all comments", choice)
            .await;
        let states: Vec<String> = relays(&w).into_iter().map(|r| r.0).collect();
        assert_eq!(states, ["applying", "applied"]);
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
            Decision::AllowOnce,
        )
        .await;
        // Claude Code took it: applied, nothing typed.
        let states: Vec<String> = relays(&w).into_iter().map(|r| r.0).collect();
        assert_eq!(states, ["applying", "applied"]);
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
            Decision::AllowOnce,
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
            Decision::AllowOnce,
        )
        .await;
        assert!(chose(root).is_empty(), "{:?}", calls(root));
        assert!(crate::cli::worker::tests_support::notices(&w).is_empty());
        w.stop();
    }

    // Prevents: an answer Claude Code took neither from its hook nor from
    // its dialog leaving the card "Applying…" (H28: applying is always
    // followed), with no way to answer in the terminal; and Try again not
    // giving it once the terminal takes keys again.
    #[tokio::test]
    async fn a_relay_that_cannot_answer_fails_with_the_attach_command_and_retries() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(
            root.join("held"),
            "Claude Artifacts — Read All Comments Tool: (MCP)",
        )
        .unwrap();
        std::fs::write(root.join("stuck"), "").unwrap();
        attached(&w).await;
        let outcome = w
            .relay_permission(
                "c1",
                "cc_p_6",
                TOOL,
                "Read all comments in claude-artifacts",
                Decision::AllowOnce,
            )
            .await;
        assert!(matches!(outcome, Relayed::Failed(_)), "{outcome:?}");
        let states = relays(&w);
        assert_eq!(states.len(), 2, "{states:?}");
        assert_eq!(states[1].0, "failed");
        assert_eq!(states[1].2, json!("claude attach ab12cd34"));
        assert!(states[1].3.as_str().is_some_and(|d| !d.is_empty()));
        let tagged: Vec<Value> = crate::cli::worker::tests_support::calls(&w)
            .into_iter()
            .filter(|(f, p)| f == "session::append" && p["custom"]["custom_type"] == "notice")
            .map(|(_, p)| p["custom"]["data"].clone())
            .collect();
        assert_eq!(tagged.len(), 1, "{tagged:?}");
        assert_eq!(tagged[0]["question_id"], "cc_p_6");
        assert!(
            tagged[0]["message"]
                .as_str()
                .unwrap()
                .contains("claude attach ab12cd34")
        );
        assert_eq!(w.with("c1", |s| s.failed_relays.len()), Some(1));

        // Try again, the terminal taking keys now.
        std::fs::remove_file(root.join("stuck")).unwrap();
        let answer = w.retry_relay("c1", "cc_p_6").await.unwrap();
        assert_eq!(answer, json!({ "state": "applied" }));
        assert_eq!(chose(root), ["chose Yes"]);
        let states: Vec<String> = relays(&w).into_iter().map(|r| r.0).collect();
        assert_eq!(states, ["applying", "failed", "applying", "applied"]);
        assert_eq!(w.with("c1", |s| s.failed_relays.len()), Some(0));
        let missing = w.retry_relay("c1", "cc_p_6").await.unwrap_err();
        assert!(missing.to_string().contains("not_found"), "{missing}");
        w.stop();
    }

    // Prevents: a card left open (and the hook waiting for good) after the
    // person answered Claude Code's dialog in the terminal, which Claude
    // Code takes without the hook (2.1.346).
    #[tokio::test]
    async fn an_answer_in_the_terminal_is_seen() {
        for (key, expected) in [("", "allowed"), ("\x1b[B", "denied")] {
            let root = tempfile::tempdir().unwrap();
            let root = root.path();
            let w = worker(root);
            std::fs::write(
                root.join("held"),
                "Claude Artifacts — Read All Comments Tool: (MCP)",
            )
            .unwrap();
            attached(&w).await;
            let watch = {
                let w = w.clone();
                tokio::spawn(async move { w.answered_in_terminal("c1", TOOL).await })
            };
            tokio::time::sleep(Duration::from_millis(400)).await;
            let pane = w.pane("c1").unwrap();
            if !key.is_empty() {
                pane.write(key.as_bytes()).unwrap();
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            pane.write(b"\r").unwrap();
            let seen = tokio::time::timeout(Duration::from_secs(5), watch)
                .await
                .expect("seen")
                .unwrap();
            assert_eq!(seen, Some(expected), "{}", pane.screen());
            w.stop();
        }
    }

    // Prevents: Claude Code waiting on a dialog nobody sees in the Chat
    // (D18), or a terminal card left open once the dialog closed.
    #[tokio::test]
    async fn a_dialog_with_no_card_opens_a_terminal_card() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), "Bash command").unwrap();
        attached(&w).await;
        w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms()))
        });
        // A hook waits: its card is coming, no terminal card.
        w.with("c1", |s| s.hooks_in_flight = 1);
        w.terminal_tick().await;
        tokio::time::sleep(Duration::from_millis(TERM_AFTER_MS + 100)).await;
        w.terminal_tick().await;
        assert_eq!(w.with("c1", |s| s.term_card.clone()), Some(None));
        w.with("c1", |s| s.hooks_in_flight = 0);
        // A launch at work handles the screen itself...
        let launching = w.with("c1", |s| s.launching.clone()).unwrap();
        let held = launching.try_lock().unwrap();
        w.terminal_tick().await;
        tokio::time::sleep(Duration::from_millis(TERM_AFTER_MS + 100)).await;
        w.terminal_tick().await;
        assert_eq!(w.with("c1", |s| s.term_card.clone()), Some(None));
        // ...unless it only waits for the prompt, which a dialog holds back
        // until the launch fails (45 s; seen live on tier 2).
        w.with("c1", |s| s.ready_wait = true);
        w.terminal_tick().await;
        tokio::time::sleep(Duration::from_millis(TERM_AFTER_MS + 100)).await;
        w.terminal_tick().await;
        drop(held);
        w.with("c1", |s| s.ready_wait = false);
        let question = w
            .with("c1", |s| s.term_card.clone())
            .flatten()
            .map(|(q, _)| q)
            .expect("a terminal card");
        assert!(question.starts_with(TERM_PREFIX), "{question}");
        // The card opens with the dialog and the attach command.
        let until = now_ms() + 3_000;
        let opened = loop {
            let open = crate::cli::worker::tests_support::calls(&w)
                .into_iter()
                .find(|(f, _)| f == "harness::ask::open");
            if let Some((_, p)) = open {
                break p;
            }
            assert!(now_ms() < until, "no card opened");
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        let terminal = &opened["request"]["terminal"];
        assert_eq!(terminal["reason"], "permission prompt");
        assert_eq!(terminal["attach"], "claude attach ab12cd34");
        assert!(
            terminal["dialog"]
                .as_str()
                .unwrap()
                .contains("Do you want to proceed?")
        );
        assert_eq!(
            opened["request"]["questions"][0]["options"][1]["label"],
            TERM_STOP
        );
        // Answered in the terminal: the card is withdrawn.
        let until = now_ms() + 3_000;
        while w.with("c1", |s| s.asks.is_empty()) == Some(true) && now_ms() < until {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        w.pane("c1").unwrap().write(b"\r").unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;
        w.terminal_tick().await;
        let withdrawn: Vec<Value> = crate::cli::worker::tests_support::calls(&w)
            .into_iter()
            .filter(|(f, _)| f == "harness::ask::withdraw")
            .map(|(_, p)| p)
            .collect();
        assert_eq!(withdrawn.len(), 1, "{withdrawn:?}");
        assert_eq!(withdrawn[0]["question_id"], question.as_str());
        assert_eq!(withdrawn[0]["reason"], "answered_in_terminal");
        assert_eq!(w.with("c1", |s| s.term_card.clone()), Some(None));
        w.stop();
    }

    // Prevents: a terminal card whose summary is the dialog's frame (a rule
    // of ─ above the MCP server question, seen live on tier 2).
    #[test]
    fn a_terminal_card_leaves_the_frame_out() {
        let dialog = "────────────\n│ New MCP server found in this project: acme-db   │\n╭──╮\n❯ Continue without using this MCP server";
        let card = terminal_card("dialog", None, dialog);
        assert_eq!(
            card["about"]["why"],
            "New MCP server found in this project: acme-db"
        );
        assert_eq!(
            card["terminal"]["dialog"],
            "New MCP server found in this project: acme-db\n❯ Continue without using this MCP server"
        );
    }

    // Prevents: an attach command the app would refuse to run (H28: one
    // line, no control characters, at most 512 bytes).
    #[test]
    fn attach_is_one_clean_line() {
        assert_eq!(
            attach_line("env CLAUDE_CONFIG_DIR='/home/dev/x' claude attach 4f2c").as_deref(),
            Some("env CLAUDE_CONFIG_DIR='/home/dev/x' claude attach 4f2c")
        );
        assert_eq!(
            attach_line("claude attach\n4f2c\x07").as_deref(),
            Some("claude attach 4f2c")
        );
        assert_eq!(
            attach_line(&format!("claude attach {}", "x".repeat(600))),
            None
        );
        assert_eq!(attach_line("  "), None);
    }
}
