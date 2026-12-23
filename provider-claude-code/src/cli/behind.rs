//! Messages the Chat sent that wait behind a question of Claude Code's.
//!
//! The apps show a card open only in the turn that asked, and send its
//! answer as a message of its own, so the asking turn ends when a card opens
//! (`cards.rs`). What that turn still had to type, and what the person sends
//! beside the card, is kept here, saved with the conversation, and typed in
//! the turn that runs once Claude Code shows its prompt: as any turn types
//! its message when Claude Code is idle, or as one sent into the turn
//! (`steer.rs`) while it goes on with the work the question interrupted.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

use crate::cli::bg;
use crate::cli::pane;
use crate::cli::sess::{Sess, Steer, Want};
use crate::cli::turns::retry_message;
use crate::cli::util::now_ms;
use crate::cli::worker::Worker;

/// A message kept for after the question.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Behind {
    pub message: Value,
    /// Its transcript entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// What its turn wanted `claude` to run with.
    #[serde(default)]
    pub want: Want,
}

/// How long Claude Code may show neither its prompt nor a dialog the worker
/// can read, or not be reached, before the messages are given up.
const BLIND_MS: u64 = if cfg!(test) { 1_000 } else { 180_000 };

const WAKES: &str = "Claude Code gets the message that waited for its question.";
pub const STOPPED: &str =
    "Stopped before your message reached Claude Code; send it again if it still counts.";

/// How long a terminal that draws nothing is before its prompt counts as
/// idle, whatever the screen reads like: Claude Code at work draws its clock.
const STILL_MS: u64 = 30_000;

/// What a look at the terminal does with the messages that wait.
enum Next {
    Nothing,
    Wake,
    Steer,
    Run(String, Behind),
}

/// The card's turn ends: what it still had to type waits behind the card.
/// True when something does.
pub fn keep(s: &mut Sess, turn_id: &str) -> bool {
    let launching = s.ready_wait;
    let Some(turn) = s.turn.as_mut().filter(|t| t.id == turn_id && !t.stopping) else {
        return false;
    };
    // A retry of a turn that reached Claude Code says "continue"; the turn
    // that answers a folder's card types the message of the one before it.
    let owes = turn.untyped
        || (launching
            && (turn.want.is_some()
                || turn.recovering
                || (s.owes_unsent.is_some() && s.unsent.is_some())));
    if !owes {
        return false;
    }
    turn.behind = true;
    turn.untyped = false;
    let first = Behind {
        message: s.unsent.take().unwrap_or_else(retry_message),
        entry: turn.entry.clone(),
        want: turn
            .want
            .clone()
            .or_else(|| s.owes_unsent.clone())
            .unwrap_or_default(),
    };
    // Sent before any that waits already.
    s.behind.insert(0, first);
    true
}

/// A message sent beside the open card, or before the ones that wait were
/// typed: it goes after them. Its turn moved past the one that asked, where
/// the apps take the card for closed, so the card opens again in this one.
/// Answers the card to withdraw.
pub fn add(s: &mut Sess, payload: &Value, entry: Option<String>, want: Want) -> Option<String> {
    let known =
        entry.is_some() && (s.typed_entry == entry || s.behind.iter().any(|b| b.entry == entry));
    if payload["retry"] != true && !known {
        s.behind.push(Behind {
            message: payload["message"].clone(),
            entry,
            want,
        });
    }
    let (question, dialog) = s.term_card.take()?;
    s.asks.retain(|(q, _)| *q != question);
    s.term_missed = 0;
    // Timed long ago: its card opens at the next look.
    s.dialog_since = Some((0, dialog));
    Some(question)
}

impl Worker {
    /// Withdraws the card `question`, which opens again below the message
    /// just sent.
    pub(crate) fn ask_below(&self, id: &str, question: &str) {
        tracing::info!(session = %id, %question, "a message came beside the card of a dialog: the card opens again after it");
        self.need_ended(question, "asked_again", None);
        self.withdraw_card(
            id,
            question,
            "other",
            Some("Asked again below your message."),
        );
    }

    /// One look at the terminal of a conversation with messages that wait:
    /// types the next one once Claude Code shows its prompt.
    pub(crate) async fn behind_tick(self: &Arc<Self>, id: &str) {
        let look = self.with(id, |s| {
            let held = s.behind.is_empty()
                || !s.asks.is_empty()
                || s.term_card.is_some()
                || s.hooks_in_flight > 0
                || s.switching > 0
                || s.launching.try_lock().is_err();
            if held {
                s.behind_looks = 0;
                s.behind_blind = None;
            }
            (!held).then(|| s.bg.clone())
        });
        let Some(Some(bg)) = look else {
            return;
        };
        let Some(pane) = self.pane(id).filter(|p| p.alive()) else {
            let Some(bg) = bg else {
                return self.give_up_behind(id, "Claude Code does not run").await;
            };
            let since = self.with(id, |s| *s.behind_blind.get_or_insert(now_ms()));
            if since.is_some_and(|since| now_ms().saturating_sub(since) >= BLIND_MS) {
                return self
                    .give_up_behind(id, "Claude Code could not be reached")
                    .await;
            }
            match bg::runs_or_asks(&self.claude_config(id), &bg).await {
                // Only the terminal client left (or the worker started again).
                Ok(true) => {
                    let _ = self.attach(id, &bg).await;
                }
                Ok(false) => self.give_up_behind(id, "Claude Code exited").await,
                Err(error) => {
                    tracing::debug!(%error, session = %id, "listing the background sessions failed")
                }
            }
            return;
        };
        let screen = pane.screen();
        let dialog = pane::open_dialog(&screen).is_some();
        let clear = pane::free_prompt(&screen);
        let now = now_ms();
        let idle = pane::quiet_for_restart(&screen) == Some(true)
            || now.saturating_sub(pane.last_output_ms()) >= STILL_MS;
        let next = self.with(id, |s| {
            if !clear {
                s.behind_looks = 0;
                // The tick gives a dialog its card; what it cannot read
                // would keep the messages for good.
                let since = *s.behind_blind.get_or_insert(now);
                if dialog {
                    s.behind_blind = None;
                }
                return (!dialog && now.saturating_sub(since) >= BLIND_MS).then_some(Next::Nothing);
            }
            s.behind_blind = None;
            // On two looks in a row: one may catch a dialog half drawn.
            s.behind_looks += 1;
            if s.behind_looks < 2 {
                return None;
            }
            // A command is a prompt of its own: never typed into other work.
            let alone = crate::cli::steer::message_refusal(&s.behind.first()?.message).is_some();
            let Some(turn) = s.turn.as_mut() else {
                return Some(Next::Wake);
            };
            // Its own message, a command, a stop or a restart goes first.
            if turn.at_its_own() || turn.stopping || turn.recovering || (alone && !idle) {
                return None;
            }
            s.behind_looks = 0;
            turn.behind = false;
            turn.held = false;
            turn.idle_since = None;
            turn.slash = false;
            let first = s.behind.remove(0);
            if idle {
                turn.wake = false;
                turn.prompt_seen = false;
                turn.command_seen = false;
                turn.untyped = true;
                turn.borrowed = true;
                turn.started_at = now;
                turn.want = Some(first.want.clone());
                turn.entry = first.entry.clone();
                s.unsent = Some(first.message.clone());
                return Some(Next::Run(turn.id.clone(), first));
            }
            s.unsent = None;
            s.typed_entry = first.entry.clone();
            turn.prompt_seen = true;
            let entry_id = first
                .entry
                .unwrap_or_else(|| format!("behind_{}", uuid::Uuid::new_v4()));
            let turn_id = turn.id.clone();
            s.steers.push(Steer {
                entry_id: entry_id.clone(),
                turn_id: turn_id.clone(),
                text: None,
                held: false,
            });
            let (me, id, message) = (self.clone(), id.to_string(), first.message);
            s.typing.push(Box::pin(async move {
                me.type_steer(&id, &entry_id, &message, pane::free_prompt)
                    .await;
                // A session resumed as another account asks about it once
                // it takes the message (`owner.rs`).
                tokio::spawn(async move { me.watch_account_question(&id, &turn_id).await });
            }));
            Some(Next::Steer)
        });
        match next.flatten() {
            None => {}
            Some(Next::Nothing) => {
                self.need_opened(
                    id,
                    &format!("message_{}", crate::cli::util::random_hex(6)),
                    "message_not_typed",
                    screen.trim(),
                    Vec::new(),
                );
                self.give_up_behind(id, "Claude Code shows no prompt").await;
            }
            Some(Next::Wake) => self.wake(id, WAKES).await,
            Some(Next::Steer) => {
                self.save_state();
                tracing::info!(session = %id, "Claude Code's question is answered: typing the message that waited for it into Claude Code's work");
            }
            Some(Next::Run(turn_id, b)) => {
                self.save_state();
                tracing::info!(session = %id, turn = %turn_id, "Claude Code's question is answered: running the message that waited for it");
                let (me, sid) = (self.clone(), id.to_string());
                // After what is still being typed.
                self.with(id, |s| {
                    s.typing.push(Box::pin(async move {
                        tokio::spawn(async move {
                            me.run_turn(&sid, &turn_id, &b.message, b.entry, b.want, None)
                                .await
                        });
                    }))
                });
            }
        }
    }

    /// The messages that wait will not be typed, and the Chat says so.
    async fn give_up_behind(self: &Arc<Self>, id: &str, why: &str) {
        if self.forget_behind(id, why) > 0 {
            self.notice(id, crate::cli::steer::LOST).await;
        }
    }

    /// Drops the messages that wait. How many there were, for the caller to
    /// say so.
    pub(crate) fn forget_behind(self: &Arc<Self>, id: &str, why: &str) -> usize {
        let lost = self
            .with(id, |s| {
                s.behind_looks = 0;
                s.behind_blind = None;
                if let Some(turn) = s.turn.as_mut().filter(|t| t.behind) {
                    turn.behind = false;
                    turn.prompt_seen = true;
                }
                std::mem::take(&mut s.behind).len()
            })
            .unwrap_or(0);
        if lost > 0 {
            tracing::warn!(session = %id, lost, why, "messages that waited for Claude Code's question were not typed");
            self.save_state();
        }
        lost
    }
}
