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
use crate::cli::sess::{Sess, Steer, Turn, Want};
use crate::cli::steer::Source;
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
    /// How many turns failed before they typed it.
    #[serde(default)]
    pub tries: u8,
}

/// The turns that may fail before they type a message: one that never can be
/// typed would keep the ones after it.
pub const TRIES: u8 = 3;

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
        tries: turn.waited.unwrap_or(0),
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
            tries: 0,
        });
    } else if payload["retry"] == true
        && s.behind_starts
        && let Some(first) = s.behind.first_mut()
    {
        // As the person set it since it failed.
        first.want = want;
    }
    let (question, dialog) = s.term_card.take()?;
    s.asks.retain(|(q, _)| *q != question);
    s.term_missed = 0;
    // Timed long ago: its card opens at the next look.
    s.dialog_since = Some((0, dialog));
    Some(question)
}

/// The messages that wait, as saved: with the one its turn took to type and
/// has not yet.
pub fn saved(s: &Sess) -> Vec<Behind> {
    let mut all = s.behind.clone();
    if let Some(turn) = &s.turn {
        all.splice(0..0, not_typed(turn, s.unsent.as_ref()));
    }
    all
}

fn not_typed(turn: &Turn, unsent: Option<&Value>) -> Option<Behind> {
    let tries = turn.waited.filter(|_| turn.untyped)?;
    Some(Behind {
        message: unsent?.clone(),
        entry: turn.entry.clone(),
        want: turn.want.clone().unwrap_or_default(),
        tries,
    })
}

/// `turn` ended before it typed the message that waited, which the harness
/// does not have for it: it waits again, for the next turn. True when it
/// failed too often, and is dropped.
pub fn put_back(s: &mut Sess, turn: &Turn) -> bool {
    if !turn.borrowed || turn.stopping {
        return false;
    }
    let Some(mut first) = not_typed(turn, s.unsent.as_ref()) else {
        return false;
    };
    s.unsent = None;
    first.tries += 1;
    let dropped = first.tries >= TRIES;
    if !dropped {
        s.behind.insert(0, first);
    }
    s.behind_failed = !s.behind.is_empty();
    dropped
}

/// A turn starts, whatever for: what a failed one put back is tried again in
/// it, and Claude Code started if it does not run.
pub fn next_turn(s: &mut Sess) {
    s.behind_starts |= std::mem::take(&mut s.behind_failed);
}

/// Whether `turn` takes a message that waits: its own one, a command, a stop
/// or a restart goes first.
fn takes(turn: &Turn) -> bool {
    !(turn.at_its_own() || turn.stopping || turn.recovering)
}

/// Hands the first message that waits to the running turn, to type it as
/// its own.
fn take(s: &mut Sess) -> Option<Next> {
    let turn = s.turn.as_mut().filter(|t| takes(t))?;
    if s.behind.is_empty() {
        return None;
    }
    let first = s.behind.remove(0);
    turn.behind = false;
    turn.held = false;
    turn.idle_since = None;
    turn.slash = false;
    turn.wake = false;
    turn.prompt_seen = false;
    turn.command_seen = false;
    turn.untyped = true;
    turn.borrowed = turn.entry.is_none() || turn.entry != first.entry;
    turn.waited = Some(first.tries);
    turn.started_at = now_ms();
    turn.want = Some(first.want.clone());
    turn.entry = first.entry.clone();
    s.unsent = Some(first.message.clone());
    s.behind_looks = 0;
    s.behind_starts = false;
    Some(Next::Run(turn.id.clone(), first))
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
                || crate::cli::message::waits(s)
                || s.hooks_in_flight > 0
                || s.switching > 0
                || s.behind_failed
                || s.owes_unsent.is_some()
                || s.turn.as_ref().is_some_and(|t| !takes(t))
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
        // Over the stream no screen is in the way. What Claude Code is at ends
        // first: its end would else count for the message, too.
        if let Some(open) = self.links.get(id) {
            // Asked first: `Open::say` locks the two the other way round.
            let free = open.free();
            let next = self.with(id, |s| match &s.turn {
                None => Some(Next::Wake),
                Some(_) if s.steers.is_empty() && free => take(s),
                Some(_) => None,
            });
            if let Some(next) = next.flatten() {
                self.go_on(id, next).await;
            }
            return;
        }
        let Some(pane) = self.pane(id).filter(|p| p.alive()) else {
            let next = self.with(id, |s| match (s.behind_starts, &s.turn) {
                (false, _) => None,
                (true, None) => Some(Next::Wake),
                (true, Some(_)) => take(s),
            });
            if let Some(next) = next.flatten() {
                return self.go_on(id, next).await;
            }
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
            // A Stop dropped them since.
            if s.behind.is_empty() {
                return None;
            }
            if s.turn.is_none() {
                return Some(Next::Wake);
            }
            // Claude Code runs a message on its way first.
            if idle && s.steers.is_empty() {
                return take(s);
            }
            // A command is a prompt of its own: never typed into other work.
            if crate::cli::steer::message_refusal(&s.behind.first()?.message).is_some() {
                return None;
            }
            let turn = s.turn.as_mut().filter(|t| takes(t))?;
            turn.behind = false;
            turn.held = false;
            turn.idle_since = None;
            turn.slash = false;
            s.behind_looks = 0;
            s.behind_starts = false;
            let first = s.behind.remove(0);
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
                typed: None,
                held: false,
            });
            let (me, id, message) = (self.clone(), id.to_string(), first.message);
            s.typing.push(Box::pin(async move {
                me.type_steer(&id, &entry_id, &message, pane::free_prompt, Source::Behind)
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
            Some(next) => self.go_on(id, next).await,
        }
    }

    async fn go_on(self: &Arc<Self>, id: &str, next: Next) {
        match next {
            Next::Nothing => {}
            Next::Wake => self.wake(id, WAKES).await,
            Next::Steer => {
                self.save_state();
                tracing::info!(session = %id, "Claude Code's question is answered: typing the message that waited for it into Claude Code's work");
            }
            Next::Run(turn_id, b) => {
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
                s.behind_failed = false;
                s.behind_starts = false;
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn waits(words: &str) -> Behind {
        serde_json::from_value(json!({ "message": words, "entry": format!("e_{words}") })).unwrap()
    }

    fn words(all: &[Behind]) -> Vec<&str> {
        all.iter().map(|b| b.message.as_str().unwrap()).collect()
    }

    /// A conversation whose turn `t2` answered the card, with `M1` and `M2`
    /// waiting.
    fn answered() -> Sess {
        let mut s = Sess::new("c1", "/w");
        let mut turn = Turn::new("t2", 1);
        turn.prompt_seen = true;
        s.turn = Some(turn);
        s.behind = vec![waits("M1"), waits("M2")];
        s
    }

    // Prevents: a message lost, with no word of it, when the worker restarts
    // after its turn took it and before it is typed (PR #2556 review).
    #[tokio::test]
    async fn a_message_is_saved_until_it_is_typed() {
        let mut s = answered();
        assert!(matches!(take(&mut s), Some(Next::Run(..))));
        assert_eq!(words(&s.behind), ["M2"]);
        assert_eq!(words(&saved(&s)), ["M1", "M2"]);
        // Nothing else goes into the turn meanwhile.
        assert!(take(&mut s).is_none());
        s.turn.as_mut().unwrap().untyped = false;
        assert_eq!(words(&saved(&s)), ["M2"]);
    }

    // Prevents: a retry that types the last of the messages that waited,
    // when the launch for the first one failed (PR #2556 review); and one
    // that can never be typed keeping the others for good.
    #[tokio::test]
    async fn a_message_that_was_not_typed_waits_for_the_next_turn() {
        let mut s = answered();
        for tries in 1..=TRIES {
            assert!(matches!(take(&mut s), Some(Next::Run(_, b)) if b.message == "M1"));
            let turn = s.turn.take().unwrap();
            assert_eq!(put_back(&mut s, &turn), tries == TRIES);
            assert!(s.behind_failed && s.unsent.is_none());
            let left: &[&str] = if tries < TRIES {
                &["M1", "M2"]
            } else {
                &["M2"]
            };
            assert_eq!(words(&s.behind), left);
            // Retry: no message of its own, and the settings of now.
            let want = Want {
                model: Some("claude-opus-5-6".into()),
                ..Default::default()
            };
            next_turn(&mut s);
            add(&mut s, &json!({ "retry": true }), None, want);
            assert!(!s.behind_failed && s.behind_starts);
            assert_eq!(words(&s.behind), left);
            assert_eq!(s.behind[0].want.model.as_deref(), Some("claude-opus-5-6"));
            let mut turn = Turn::new("t3", 1);
            turn.prompt_seen = true;
            s.turn = Some(turn);
        }
    }

    // Prevents: a message behind a command waiting for another turn once
    // the command ran, or for one that failed after it was typed (PR #2556
    // review).
    #[tokio::test]
    async fn a_message_goes_on_once_the_one_before_it_was_typed() {
        let mut s = answered();
        take(&mut s);
        s.turn.as_mut().unwrap().untyped = false;
        s.unsent = None;
        let turn = s.turn.take().unwrap();
        assert!(!put_back(&mut s, &turn));
        assert!(!s.behind_failed);
        assert_eq!(words(&s.behind), ["M2"]);
    }

    // Prevents: an agent told that its sub-agent failed for good, when the
    // message that waited is the one its turn is for (PR #2556 review).
    #[tokio::test]
    async fn a_turn_types_its_own_message_after_the_card() {
        let mut s = answered();
        s.turn.as_mut().unwrap().entry = Some("e_M1".into());
        take(&mut s);
        assert!(!s.turn.as_ref().unwrap().borrowed);
        s.turn.as_mut().unwrap().untyped = false;
        s.turn.as_mut().unwrap().prompt_seen = true;
        take(&mut s);
        assert!(s.turn.as_ref().unwrap().borrowed);
    }

    // Prevents: a stopped turn, or one at a command, typing them.
    #[tokio::test]
    async fn a_turn_that_is_stopped_or_at_a_command_takes_none() {
        for change in [
            (|t| t.stopping = true) as fn(&mut Turn),
            |t| t.slash = true,
            |t| t.prompt_seen = false,
            |t| t.recovering = true,
        ] {
            let mut s = answered();
            change(s.turn.as_mut().unwrap());
            assert!(take(&mut s).is_none());
            assert_eq!(words(&s.behind), ["M1", "M2"]);
        }
        let mut s = answered();
        s.behind.clear();
        assert!(take(&mut s).is_none());
    }
}
