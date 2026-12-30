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

use crate::cli::cards::{
    InFlight, TERM_CHOICE_PREFIX, TERM_PREFIX, WITHDRAW_HOOK_GONE, WITHDRAW_IN_TERMINAL,
    WITHDRAW_TURN_STOPPED, is_hook_card,
};
use crate::cli::config::NS;
use crate::cli::owner::{DOWN, DRAW_MS, UP, choose};
use crate::cli::pane::{self, Pane};
use crate::cli::permission::Decision;
use crate::cli::sess::{Asked, FailedRelay, OpenCall, Sess};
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
/// Permissions asked for kept per conversation ([`Asked`]).
const ASKED_KEPT: usize = 256;
/// Failed relays kept per conversation.
const FAILED_KEPT: usize = 8;
/// A relay outcome the harness did not take is reported again after this
/// (times the reports so far), at most [`REPORT_TRIES`] times by the tick;
/// Try again reports it again at any time.
const REPORT_AFTER_MS: u64 = 10_000;
const REPORT_TRIES: u32 = 10;
/// Relay outcomes the harness has not taken kept per conversation.
const REPORTS_KEPT: usize = 64;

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

/// A dialog that closed in the terminal with no outcome the screen tells.
pub const CLOSED_IN_TERMINAL: &str = "closed_in_terminal";

/// What the terminal shows once a permission dialog closed: `denied` when
/// Claude Code says the call did not run, else [`CLOSED_IN_TERMINAL`]
/// (never `allowed`: a closed dialog does not say the call ran).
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
    if denied { "denied" } else { CLOSED_IN_TERMINAL }
}

/// The harness function a relay state goes to, and its request.
pub(crate) const RELAY_FN: &str = "harness::ask::relay";

pub(crate) fn relayed(
    id: &str,
    question: &str,
    state: &str,
    choice: &str,
    detail: Option<&str>,
) -> Value {
    let mut payload = json!({ "session_id": id, "question_id": question, "state": state });
    // Without one, the harness keeps the choice it knows.
    if !choice.is_empty() {
        payload["choice"] = json!(choice);
    }
    if let Some(detail) = detail {
        payload["detail"] = json!(crate::cli::js::clip(detail, 1_000));
    }
    payload
}

/// The permission dialog `pane` shows, as its identity.
fn shown_identity(pane: &Pane) -> Option<String> {
    pane::permission_dialog(&pane.screen()).map(|d| pane::dialog_identity(&d))
}

/// Whether the person did not give the same answer (allow, or deny) to every
/// one of these calls: a dialog that may be about any of them gets none.
fn split(about: &[Asked]) -> bool {
    let mut answers = about
        .iter()
        .map(|a| a.answer.as_ref().map(|(decision, _)| decision.allows()));
    match answers.next() {
        None => false,
        Some(None) => true,
        Some(first) => answers.any(|a| a != first),
    }
}

/// Whether a hook or a relay of the conversation is at work: any in flight
/// but the hooks whose card waits for the person.
fn at_work(s: &Sess) -> bool {
    let waiting = s.asks.iter().filter(|(q, _)| is_hook_card(q)).count();
    s.hooks_in_flight as usize > waiting
}

/// Whether no card that waits for the person can be about the dialog `screen`
/// shows: none waits, or it is a permission dialog, and surely not of the
/// call of any of them ([`pane::dialog_is_anothers`]). Claude Code asks for
/// several calls at once, its sub-agents' too, and the dialog of one with no
/// card (its hook failed) waits however long the others' cards do.
fn no_card_about(s: &Sess, screen: &str) -> bool {
    if s.asks.is_empty() {
        return true;
    }
    let Some(dialog) = pane::permission_dialog(screen).filter(|_| !s.none_beside) else {
        return false;
    };
    s.asks.iter().all(|(question, _)| {
        if !is_hook_card(question) {
            return false;
        }
        // A question of Claude's (`cc_q_`) shows no dialog while it waits.
        !question.starts_with("cc_p_")
            || s.asked
                .iter()
                .find(|a| a.question == *question)
                .is_some_and(|a| pane::dialog_is_anothers(&dialog, &a.tool, &a.input))
    })
}

/// What came of an answer given in the terminal ([`Worker::answer_dialog`]).
enum Typed {
    Given,
    /// Another dialog, or none, or one it may not be given to.
    Gone,
    Failed(String),
}

impl Worker {
    /// The attach command of the conversation's session, as a relay sends it.
    pub(crate) fn attach_of(&self, id: &str) -> Option<String> {
        let config = self.claude_config(id);
        let bg = self.with(id, |s| s.bg.clone()).flatten()?;
        attach_line(&crate::cli::folder::attach_command(
            config.config_dir_env.as_deref(),
            &bg,
        ))
    }

    /// `harness::ask::relay` (H28), from the connection that registered
    /// `<ns>::harness::answer`; true when the harness took it.
    pub async fn relay_state(
        &self,
        id: &str,
        question: &str,
        state: &str,
        choice: &str,
        attach: Option<&str>,
        detail: Option<&str>,
    ) -> bool {
        let mut payload = relayed(id, question, state, choice, detail);
        if let Some(attach) = attach {
            payload["attach"] = json!(attach);
        }
        match self.call(RELAY_FN, payload, 10_000).await {
            Ok(_) => true,
            Err(error) => {
                tracing::warn!(%error, %question, %state, "harness::ask::relay failed");
                false
            }
        }
    }

    /// Keeps `failed` for Try again (and the tick), in place of an earlier
    /// record of its card. Past [`FAILED_KEPT`] answers still to give, the
    /// oldest goes; an outcome the harness has not taken stays (up to
    /// [`REPORTS_KEPT`]), or its card would answer Try again `not_found`.
    fn keep_failed(&self, id: &str, failed: FailedRelay) {
        self.with(id, |s| {
            s.failed_relays.retain(|f| f.question != failed.question);
            s.failed_relays.push(failed);
            for (closed, kept) in [(false, FAILED_KEPT), (true, REPORTS_KEPT)] {
                let of_kind = |f: &FailedRelay| f.closed.is_some() == closed;
                if s.failed_relays.iter().filter(|f| of_kind(f)).count() > kept
                    && let Some(at) = s.failed_relays.iter().position(of_kind)
                {
                    s.failed_relays.remove(at);
                }
            }
        });
    }

    /// Ends the relay of the failed `failed` whose dialog went (`detail`);
    /// its record stays, with `detail`, while the harness does not take it.
    async fn close_failed(&self, id: &str, failed: &FailedRelay, detail: &str) -> bool {
        let reported = self
            .close_relay(id, &failed.question, &failed.decision.choice(), detail)
            .await;
        self.with(id, |s| {
            if reported {
                s.failed_relays.retain(|f| f.question != failed.question);
            } else if let Some(f) = s
                .failed_relays
                .iter_mut()
                .find(|f| f.question == failed.question)
            {
                f.closed = Some(detail.to_string());
                f.reports += 1;
                f.next_report_ms = now_ms() + REPORT_AFTER_MS * u64::from(f.reports);
            }
        });
        reported
    }

    /// Sends, off the tick, the relay outcomes of `id` that are due: one
    /// report in flight per card (marked so until it ends).
    fn report_closed_relays(self: &Arc<Self>, id: &str) {
        let now = now_ms();
        let due: Vec<FailedRelay> = self
            .with(id, |s| {
                s.failed_relays
                    .iter_mut()
                    .filter(|f| f.closed.is_some())
                    .filter(|f| f.reports < REPORT_TRIES && f.next_report_ms <= now)
                    .map(|f| {
                        f.next_report_ms = u64::MAX;
                        f.clone()
                    })
                    .collect()
            })
            .unwrap_or_default();
        let Some(retrying) = self.with(id, |s| s.retrying.clone()) else {
            return;
        };
        for failed in due {
            let (me, id, retrying) = (self.clone(), id.to_string(), retrying.clone());
            tokio::spawn(async move {
                // After a Try again that runs: it may have reported the
                // outcome (gone) or tried (no longer claimed by the tick).
                let _retrying = retrying.lock().await;
                let claimed = me.with(&id, |s| {
                    s.failed_relays
                        .iter()
                        .any(|f| f.question == failed.question && f.next_report_ms == u64::MAX)
                });
                if claimed != Some(true) {
                    return;
                }
                let detail = failed.closed.clone().unwrap_or_default();
                me.close_failed(&id, &failed, &detail).await;
            });
        }
    }

    /// After the answer `decision` to the permission card `question` for
    /// `tool` (`label`: its plain line) went back to Claude Code through its
    /// hook: reports `applying`, then `applied` once Claude Code took it, or
    /// answers its dialog with the same choice when the terminal still asks
    /// about `tool` once Claude Code had time to take it (the same dialog all
    /// along and no other card waiting), and reports `applied` or, when that
    /// fails, `failed` with the attach command. Never leaves `applying`.
    /// `raised`: the dialog the card was raised by ([`Self::raised_dialog`]
    /// when its answer came), the only one it answers.
    pub async fn relay_permission(
        self: &Arc<Self>,
        id: &str,
        question: &str,
        tool: &str,
        label: &str,
        decision: Decision,
        raised: Option<String>,
    ) -> Relayed {
        self.relay_permission_again(id, question, tool, label, decision, Err(raised))
            .await
    }

    /// The identity of the permission dialog about the call of `tool` with
    /// `input` the terminal shows now: when a card's answer comes, before
    /// the hook gives it to Claude Code, the dialog that raised the card.
    /// None when it may be another call's that the person did not answer the
    /// same way ([`Self::asked_about`]).
    pub fn raised_dialog(&self, id: &str, tool: &str, input: &Value) -> Option<String> {
        let dialog = pane::permission_dialog(&self.pane(id)?.screen())?;
        (self.may_be_about(id, &dialog, tool, input) && !split(&self.asked_about(id, &dialog)))
            .then(|| pane::dialog_identity(&dialog))
    }

    /// Whether `dialog` may be about the call of `tool` with `input`: not
    /// when it shows other calls asked for, and not this one.
    fn may_be_about(&self, id: &str, dialog: &str, tool: &str, input: &Value) -> bool {
        let about = self.asked_about(id, dialog);
        let own = about.is_empty() || about.iter().any(|a| a.tool == tool && a.input == *input);
        own && pane::dialog_asks(dialog, tool, input)
    }

    /// Whether a permission card waits whose call is not among those kept: a
    /// dialog may then be about a call the worker cannot tell it from.
    fn untold_waits(&self, id: &str) -> bool {
        self.with(id, |s| {
            s.asks
                .iter()
                .any(|(q, _)| q.starts_with("cc_p_") && !s.asked.iter().any(|a| a.question == *q))
        })
        .unwrap_or(false)
    }

    /// Keeps that Claude Code asks for the call of `tool` with `input` in
    /// the card `question` (`label`: its plain line).
    pub fn note_asked(&self, id: &str, question: &str, tool: &str, input: &Value, label: &str) {
        self.with(id, |s| {
            s.asked.retain(|a| a.question != question);
            s.asked.push(Asked {
                question: question.to_string(),
                tool: tool.to_string(),
                input: input.clone(),
                label: label.to_string(),
                answer: None,
            });
            if s.asked.len() > ASKED_KEPT {
                s.asked.remove(0);
            }
        });
    }

    /// Keeps the person's `decision` on the card `question`.
    pub fn note_answered(&self, id: &str, question: &str, decision: &Decision) {
        self.with(id, |s| {
            if let Some(a) = s.asked.iter_mut().find(|a| a.question == question) {
                a.answer = Some((decision.clone(), now_ms()));
            }
        });
    }

    /// The calls asked for that `dialog` may be about: those it shows, else
    /// those of the tool it names that it does not surely differ from
    /// ([`pane::dialog_is_anothers`]). Claude Code asks for several at once
    /// and shows one dialog at a time, and two tools of a server called with
    /// the same arguments can read the same: more than one is no error.
    fn asked_about(&self, id: &str, dialog: &str) -> Vec<Asked> {
        self.with(id, |s| {
            let by = |fits: &dyn Fn(&Asked) -> bool| -> Vec<Asked> {
                s.asked.iter().filter(|a| fits(a)).cloned().collect()
            };
            let shown = by(&|a| pane::dialog_shows_call(dialog, &a.tool, &a.input));
            if shown.is_empty() {
                by(&|a| pane::dialog_asks(dialog, &a.tool, &a.input))
            } else {
                shown
            }
        })
        .unwrap_or_default()
    }

    /// The call `dialog` shows whose answer the person gave in the Chat:
    /// None when it may be another's too that waits, that they answered the
    /// other way, or that they were not asked about.
    fn answered_call(&self, id: &str, dialog: &str) -> Option<Asked> {
        let about = self.asked_about(id, dialog);
        let first = about.first()?.clone();
        (pane::dialog_shows_call(dialog, &first.tool, &first.input)
            && !split(&about)
            && !self.unasked_call(id, dialog))
        .then_some(first)
    }

    /// Whether `dialog` may show an open call with no card known here: its
    /// hook comes late, or never does. An answer is for one call only.
    fn unasked_call(&self, id: &str, dialog: &str) -> bool {
        self.with(id, |s| {
            let shown: Vec<&OpenCall> = s
                .open_calls
                .iter()
                .filter(|c| pane::dialog_shows_call(dialog, &c.tool, &c.input))
                .collect();
            shown.iter().any(|c| {
                let same = |tool: &str, input: &Value| tool == c.tool && *input == c.input;
                let open = shown.iter().filter(|o| same(&o.tool, &o.input)).count();
                let asked = s.asked.iter().filter(|a| same(&a.tool, &a.input)).count();
                let given = s.given.iter().filter(|(t, i)| same(t, i)).count();
                open > asked + given
            })
        })
        .unwrap_or(false)
    }

    /// The conversation whose terminal asks for the calls of `id`: itself,
    /// or the one its sub-agent works for.
    fn asks_in(&self, id: &str) -> String {
        let w = self.world();
        let mut id = id;
        // As deep as sub-agents go, and never around in a circle.
        for _ in 0..16 {
            match w.sessions.get(id).and_then(|s| s.parent.as_deref()) {
                Some(parent) => id = parent,
                None => break,
            }
        }
        id.to_string()
    }

    /// Claude Code made the call `call` in the conversation `id`.
    pub fn call_began(&self, id: &str, call: &str, tool: &str, input: &Value) {
        // Only these are known by what their dialog shows.
        if tool != "Bash" && !tool.starts_with("mcp__") {
            return;
        }
        self.with(&self.asks_in(id), |s| {
            if s.open_calls.iter().any(|c| c.id == call) {
                return;
            }
            s.open_calls.push(OpenCall {
                id: call.to_string(),
                tool: tool.to_string(),
                input: input.clone(),
            });
            if s.open_calls.len() > ASKED_KEPT {
                let gone = s.open_calls.remove(0);
                if let Some(at) = s
                    .given
                    .iter()
                    .position(|(t, i)| *t == gone.tool && *i == gone.input)
                {
                    s.given.remove(at);
                }
            }
        });
    }

    /// The call `call` ended: the answer it had is no other's.
    pub fn call_ended(&self, id: &str, call: &str) {
        self.with(&self.asks_in(id), |s| {
            let Some(at) = s.open_calls.iter().position(|c| c.id == call) else {
                return;
            };
            let ended = s.open_calls.remove(at);
            let same = |tool: &str, input: &Value| tool == ended.tool && *input == ended.input;
            // Which of the equal calls ended is not known: answered in
            // different ways, no answer kept is surely another's.
            let mut answers = s
                .asked
                .iter()
                .filter(|a| same(&a.tool, &a.input))
                .filter_map(|a| a.answer.as_ref().map(|(decision, _)| decision.choice()));
            let first = answers.next();
            if answers.any(|a| Some(a) != first) {
                s.asked
                    .retain(|a| !same(&a.tool, &a.input) || a.answer.is_none());
                s.given.retain(|(t, i)| !same(t, i));
                return;
            }
            if let Some(at) = s.given.iter().position(|(t, i)| same(t, i)) {
                s.given.remove(at);
                return;
            }
            let waits = |question: &str| s.asks.iter().any(|(q, _)| q == question);
            if let Some(at) = s
                .asked
                .iter()
                .position(|a| same(&a.tool, &a.input) && !waits(&a.question))
            {
                s.asked.remove(at);
            }
        });
    }

    /// Keeps that the open call of the card `question` gets its answer in
    /// its dialog (`given`), or that it did not after all.
    fn note_given(&self, id: &str, question: &str, given: bool) {
        self.with(id, |s| {
            let Some(a) = s.asked.iter().find(|a| a.question == question) else {
                return;
            };
            let same = |tool: &str, input: &Value| tool == a.tool && *input == a.input;
            if !given {
                if let Some(at) = s.given.iter().position(|(t, i)| same(t, i)) {
                    s.given.remove(at);
                }
            } else if s.open_calls.iter().any(|c| same(&c.tool, &c.input)) {
                s.given.push((a.tool.clone(), a.input.clone()));
            }
        });
    }

    /// [`Self::relay_permission`]; `retry`: Ok, the earlier relay of this
    /// answer that failed (Try again): only its dialog is answered, and one
    /// no longer there closed in the terminal since, not through the hook;
    /// Err, the first relay's `raised`.
    async fn relay_permission_again(
        self: &Arc<Self>,
        id: &str,
        question: &str,
        tool: &str,
        label: &str,
        decision: Decision,
        retry: Result<&FailedRelay, Option<String>>,
    ) -> Relayed {
        let _flight = InFlight::new(self, id);
        let choice = decision.choice();
        self.relay_state(id, question, "applying", &choice, None, None)
            .await;
        let (outcome, dialog) = self
            .give_in_terminal(id, question, tool, label, &decision, retry)
            .await;
        let record = |dialog: Option<String>, closed: Option<String>| FailedRelay {
            question: question.to_string(),
            tool: tool.to_string(),
            label: label.to_string(),
            decision: decision.clone(),
            at_ms: now_ms(),
            reports: u32::from(closed.is_some()),
            next_report_ms: now_ms() + REPORT_AFTER_MS,
            dialog,
            closed,
        };
        match &outcome {
            Relayed::Applied(detail) => {
                // A Try again's record stays, claimed (the tick leaves it),
                // until the harness takes the outcome: a second Try again
                // finds it and waits for this one.
                self.with(id, |s| {
                    if let Some(f) = s.failed_relays.iter_mut().find(|f| f.question == question) {
                        f.closed = Some(detail.clone());
                        f.next_report_ms = u64::MAX;
                    }
                });
                // Kept until the harness takes it: the tick and Try again
                // report it again, and never give the answer again.
                if self.close_relay(id, question, &choice, detail).await {
                    self.with(id, |s| s.failed_relays.retain(|f| f.question != question));
                } else {
                    self.keep_failed(id, record(None, Some(detail.clone())));
                }
            }
            Relayed::Failed(why) => {
                let attach = self.attach_of(id);
                self.keep_failed(id, record(dialog, None));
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
        retry: Result<&FailedRelay, Option<String>>,
    ) -> (Relayed, Option<String>) {
        // No dialog: Claude Code took the hook's answer; on a retry, the
        // dialog went without it (answered in the terminal, or a Stop).
        let taken = || match retry {
            Err(_) => Relayed::Applied(decision.detail().to_string()),
            Ok(failed) => Relayed::Applied(self.closed_since(id, failed.at_ms).to_string()),
        };
        let Some(pane) = self.pane(id) else {
            return (taken(), None);
        };
        // Only the dialog the answer was for (the one that raised the card,
        // or the one a failed relay was about): another (the next call of
        // the same tool) waits for an answer of its own, and none seen then
        // is never answered blind.
        let expected = match &retry {
            Ok(failed) => failed.dialog.as_deref(),
            Err(raised) => raised.as_deref(),
        };
        let Some(dialog) = self.still_asked(id, question, &pane, tool, expected).await else {
            // A first relay's dialog another took the place of meanwhile
            // (not gone): what the terminal shows, never the answer.
            let screen = pane.screen();
            if let Err(Some(raised)) = &retry
                && pane::permission_dialog(&screen)
                    .is_some_and(|d| pane::dialog_identity(&d) != *raised)
            {
                return (
                    Relayed::Applied(terminal_outcome(&screen).to_string()),
                    None,
                );
            }
            return (taken(), None);
        };
        let identity = pane::dialog_identity(&dialog);
        match expected {
            Some(expected) if expected == identity => {}
            // A first relay's dialog was replaced: what the terminal shows,
            // never the answer it did not see taken.
            Some(_) if retry.is_err() => {
                return (
                    Relayed::Applied(terminal_outcome(&pane.screen()).to_string()),
                    None,
                );
            }
            Some(_) => return (taken(), None),
            // Not known to be the dialog of this answer: what the terminal
            // shows, as above. If it was, the tick gives it the answer, or a
            // card with its own options.
            None => {
                return (
                    Relayed::Applied(terminal_outcome(&pane.screen()).to_string()),
                    None,
                );
            }
        }
        match self
            .answer_dialog(id, question, tool, label, decision, &pane, &dialog)
            .await
        {
            // The worker gave the answer: what it did, on a retry too.
            Typed::Given => (Relayed::Applied(decision.detail().to_string()), None),
            Typed::Gone => (
                Relayed::Applied(terminal_outcome(&pane.screen()).to_string()),
                None,
            ),
            Typed::Failed(why) => (Relayed::Failed(why), Some(identity)),
        }
    }

    /// Chooses the person's `decision` on the card `question` in `dialog`,
    /// which the terminal shows, and says so in the Chat.
    #[allow(clippy::too_many_arguments)]
    async fn answer_dialog(
        self: &Arc<Self>,
        id: &str,
        question: &str,
        tool: &str,
        label: &str,
        decision: &Decision,
        pane: &Pane,
        dialog: &str,
    ) -> Typed {
        let identity = pane::dialog_identity(dialog);
        let allow = decision.allows();
        // The same dialog, whole, and not one another call may have raised
        // that the person did not answer so: never an answer for one given
        // to another.
        let same = |screen: &str| {
            pane::permission_dialog(screen).is_some_and(|d| {
                pane::dialog_identity(&d) == identity
                    && !self.untold_waits(id)
                    && self.asked_about(id, &d).iter().all(|a| {
                        a.answer
                            .as_ref()
                            .is_some_and(|(given, _)| given.allows() == allow)
                    })
            })
        };
        let Some(launching) = self.with(id, |s| s.launching.clone()) else {
            return Typed::Failed("the conversation is gone".into());
        };
        let Ok(_launching) =
            tokio::time::timeout(Duration::from_millis(LOCK_MS), launching.lock_owned()).await
        else {
            return Typed::Failed("the session was busy".into());
        };
        if !same(&pane.screen()) {
            return Typed::Gone;
        }
        tracing::info!(session = %id, %tool, "Claude Code did not take the Chat's permission answer from its hook; answering its dialog");
        // Before the keys: the call may end before its dialog is seen to go.
        self.note_given(id, question, true);
        // Each key from a screen that still shows this dialog.
        let answered = if allow {
            choose(pane, "Yes", |o| o == "Yes", UP, same).await
        } else {
            choose(pane, "No", |o| o.starts_with("No"), DOWN, same).await
        };
        let closed = answered.is_ok() && closes(pane, dialog).await;
        drop(_launching);
        if !closed {
            self.note_given(id, question, false);
            return Typed::Failed(
                answered
                    .err()
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "its dialog did not close".into()),
            );
        }
        self.with(id, |s| s.asked.retain(|a| a.question != question));
        let what = decision.detail();
        // The terminal's Yes allows this call only: what the Always choice
        // promised is kept by the worker (D111).
        let kept = match decision {
            Decision::Always { scope, updates, .. } if scope == "project" => {
                match self.save_project_rules(id, updates) {
                    Ok(texts) if !texts.is_empty() => format!(
                        " The rule {} is saved in .claude/settings.local.json.",
                        texts.join(", ")
                    ),
                    Ok(_) => String::new(),
                    Err(error) => format!(
                        " The rule could not be saved in .claude/settings.local.json ({error}): Claude Code asks again next time."
                    ),
                }
            }
            Decision::Always { text, updates, .. } => {
                if self.rule_kept(id, updates, tool) {
                    format!(" The rule {text} is kept for this conversation.")
                } else {
                    format!(
                        " The rule {text} could not be kept for this conversation: Claude Code asks again next time."
                    )
                }
            }
            _ => String::new(),
        };
        self.notice_about(
            id,
            &format!(
                "Claude Code takes the answer for {label} only in its terminal, so the Chat answered there: {what}.{kept}"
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
        Typed::Given
    }

    /// Ends the relays the harness still calls failed that this worker does
    /// not know: an earlier worker's, gone with what it was to type, so their
    /// items asked for a Try again that could do nothing. With `only` (a
    /// conversation and its card), that one. A dialog that still waits gets a
    /// card of its own from the tick, which needs the session's screen. True
    /// when one ended.
    pub async fn close_left_relays(self: &Arc<Self>, only: Option<(&str, &str)>) -> bool {
        let listed = self
            .call("harness::needs-you::list", json!({}), 10_000)
            .await;
        let items = match listed {
            Ok(list) => list["items"].as_array().cloned().unwrap_or_default(),
            Err(error) => {
                tracing::info!(%error, "the answers left in the terminal could not be listed");
                return false;
            }
        };
        let mut closed = false;
        for item in items.iter().filter(|i| i["kind"] == "relay_failed") {
            let (Some(id), Some(question)) = (
                item["session_id"].as_str(),
                item["ref"]["question_id"].as_str(),
            ) else {
                continue;
            };
            if only.is_some_and(|only| only != (id, question)) {
                continue;
            }
            // Another worker's conversation is not here; a held message's
            // relay is its own to end (`message.rs`).
            let left = self.with(id, |s| {
                !question.starts_with(crate::cli::held::MSG_PREFIX)
                    && s.asked.iter().all(|a| a.question != question)
                    && s.failed_relays.iter().all(|f| f.question != question)
            });
            if left != Some(true)
                || !self
                    .relay_state(id, question, "applied", "", None, Some(CLOSED_IN_TERMINAL))
                    .await
            {
                continue;
            }
            tracing::info!(session = %id, %question, "an answer an earlier worker left in the terminal: its relay ended");
            self.need_ended(question, need_outcome(CLOSED_IN_TERMINAL), None);
            closed = true;
            if self.pane(id).is_none()
                && let Some(bg) = self.with(id, |s| s.bg.clone()).flatten()
                && matches!(
                    crate::cli::bg::find(&self.claude_config(id), &bg).await,
                    Ok(Some(_))
                )
            {
                let _ = self.attach(id, &bg).await;
            }
        }
        closed
    }

    /// `claude-code::permissions::retry-relay`: gives a failed answer in
    /// the terminal again (the card's Try again).
    pub async fn retry_relay(self: &Arc<Self>, id: &str, question: &str) -> Result<Value, Error> {
        let record = || {
            self.with(id, |s| {
                s.failed_relays
                    .iter()
                    .find(|f| f.question == question)
                    .cloned()
            })
            .flatten()
        };
        let not_found = || Error::Remote {
            code: "not_found".into(),
            message: format!("No answer to {question} waits to be given in the terminal."),
            stacktrace: None,
        };
        let retrying = self
            .with(id, |s| s.retrying.clone())
            .ok_or_else(not_found)?;
        if question.starts_with(crate::cli::held::MSG_PREFIX) {
            let applied = self.retry_held(id, question).await.ok_or_else(not_found)?;
            return Ok(json!({ "state": if applied { "applied" } else { "failed" } }));
        }
        if record().is_none() && self.close_left_relays(Some((id, question))).await {
            return Ok(json!({ "state": "applied" }));
        }
        record().ok_or_else(not_found)?;
        // One Try again at a time: a second one waits, and takes the first's
        // outcome when it ended the relay.
        let _retrying = retrying.lock().await;
        let Some(failed) = record() else {
            return Ok(json!({ "state": "applied" }));
        };
        // Its dialog went already: only the harness has not taken how.
        if let Some(detail) = failed.closed.clone() {
            let reported = self.close_failed(id, &failed, &detail).await;
            return Ok(json!({ "state": if reported { "applied" } else { "failed" } }));
        }
        let outcome = self
            .relay_permission_again(
                id,
                question,
                &failed.tool,
                &failed.label,
                failed.decision.clone(),
                Ok(&failed),
            )
            .await;
        let state = match outcome {
            Relayed::Applied(detail) => {
                let outcome = match detail.as_str() {
                    CLOSED_IN_TERMINAL => "closed_in_terminal",
                    WITHDRAW_TURN_STOPPED => "stopped",
                    _ => "chosen_in_chat",
                };
                self.need_ended(question, outcome, None);
                "applied"
            }
            Relayed::Failed(_) => "failed",
        };
        Ok(json!({ "state": state }))
    }

    /// The permission dialog about `tool`, or the `expected` one (known by
    /// its call when it does not name the tool, [`pane::dialog_asks`]), the
    /// terminal still shows once Claude Code had time to take the hook's
    /// answer: the same all along, with no card waiting that it may be about
    /// (a dialog drawn after has a card of its own), and not one that shows
    /// another call asked for than the card `question`'s (its own answer
    /// goes to it, [`Self::terminal_tick`]).
    async fn still_asked(
        &self,
        id: &str,
        question: &str,
        pane: &Pane,
        tool: &str,
        expected: Option<&str>,
    ) -> Option<String> {
        let since = now_ms();
        let mut first: Option<String> = None;
        loop {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let dialog = pane::permission_dialog(&pane.screen())?;
            if expected != Some(pane::dialog_identity(&dialog).as_str()) {
                let about = self.asked_about(id, &dialog);
                let own = |a: &Asked| a.question == question;
                let anothers = !about.is_empty() && !about.iter().any(own);
                // One not kept as asked for: only its tool is known.
                let asked = self.with(id, |s| s.asked.iter().find(|a| own(a)).cloned());
                let names = match asked.flatten() {
                    Some(a) => pane::dialog_asks(&dialog, &a.tool, &a.input),
                    None => pane::dialog_names_tool(&dialog, tool),
                };
                if anothers || !names {
                    return None;
                }
            }
            match &first {
                None => first = Some(dialog),
                Some(seen) if pane::dialog_identity(seen) != pane::dialog_identity(&dialog) => {
                    return None;
                }
                Some(_) => {}
            }
            // Another card waits, and Claude Code asks for several calls at
            // once: this dialog is known as the one answered.
            let own = || {
                first.as_deref().is_some_and(|d| {
                    expected == Some(pane::dialog_identity(d).as_str())
                        && self.answered_call(id, d).is_some()
                        && !self.untold_waits(id)
                })
            };
            if self.with(id, |s| s.asks.is_empty()) != Some(true) && !own() {
                return None;
            }
            if now_ms().saturating_sub(since) >= TAKEN_MS {
                return first;
            }
        }
    }

    /// While a permission card about the call of `tool` with `input` waits:
    /// answers once the person answered Claude Code's own dialog in the
    /// terminal (it showed, then closed on two looks in a row; a hint in
    /// place of its footer is no close), with what the terminal shows after.
    /// Pends for good otherwise.
    pub async fn answered_in_terminal(
        &self,
        id: &str,
        tool: &str,
        input: &Value,
    ) -> Option<&'static str> {
        let mut seen: Option<String> = None;
        let mut gone = 0;
        loop {
            tokio::time::sleep(Duration::from_millis(WATCH_MS)).await;
            let Some(pane) = self.pane(id) else {
                gone = 0;
                continue;
            };
            let screen = pane.screen();
            match pane::permission_dialog(&screen) {
                Some(dialog) if self.may_be_about(id, &dialog, tool, input) => {
                    seen = Some(dialog);
                    gone = 0;
                }
                _ if seen
                    .as_deref()
                    .is_some_and(|dialog| pane::still_shows(&screen, dialog)) =>
                {
                    gone = 0;
                }
                _ if seen.is_some() => {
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
        self.need_opened(
            id,
            question,
            "answer_not_taken",
            &format!("{label}{why}"),
            Vec::new(),
        );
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
    /// question), the same for [`TERM_AFTER_MS`], gets the answer the person
    /// gave its call in the Chat, or else opens a `cc_term_` card;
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
            self.report_closed_relays(&id);
            self.send_all_due(&id);
            self.behind_tick(&id).await;
            let Some(pane) = self.pane(&id) else {
                self.held_adrift(&id).await;
                continue;
            };
            // A launch handles what its session shows, unless it only waits
            // for the prompt (a dialog there would fail it after 45 s).
            if self.with(&id, |s| !s.ready_wait && s.launching.try_lock().is_err()) != Some(false) {
                continue;
            }
            // A message from another session, on a card of its own.
            if self.held_tick(&id, &pane).await {
                continue;
            }
            let screen = pane.screen();
            let dialog = pane::open_dialog(&screen);
            // Claude Code's prompt and no dialog: it asks for none of the
            // calls answered any more (the last answer had time to reach it).
            // One whose hook is in flight may not have its card yet, and a
            // dialog with a hint in place of its footer still waits.
            if dialog.is_none() && pane::shows_prompt(&screen) && !pane::points_at_option(&screen) {
                let now = now_ms();
                self.with(&id, |s| {
                    let asking = s.hooks_in_flight > 0;
                    let waiting: Vec<&String> = s.asks.iter().map(|(q, _)| q).collect();
                    s.asked.retain(|a| match &a.answer {
                        Some((_, at)) => now.saturating_sub(*at) < TERM_AFTER_MS,
                        None => asking || waiting.contains(&&a.question),
                    });
                });
            }
            // Failed relays whose dialog went meanwhile (none shows, or
            // another; a hint in place of its footer is neither): answered
            // in the terminal (what it shows after, never "allowed"), or
            // gone with a Stop (`turn_stopped`).
            let shown = pane::permission_dialog(&screen).map(|d| pane::dialog_identity(&d));
            let gone: Vec<FailedRelay> = self
                .with(&id, |s| {
                    if at_work(s) {
                        return Vec::new();
                    }
                    s.failed_relays
                        .iter()
                        .filter(|f| f.closed.is_none())
                        .filter(|f| match (&shown, &f.dialog) {
                            (None, Some(dialog)) => !pane::still_shows(&screen, dialog),
                            (Some(shown), Some(dialog)) => shown != dialog,
                            (_, None) => true,
                        })
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            for failed in gone {
                let detail = self.closed_since(&id, failed.at_ms);
                self.need_ended(&failed.question, need_outcome(detail), None);
                self.with(&id, |s| {
                    if let Some(f) = s
                        .failed_relays
                        .iter_mut()
                        .find(|f| f.question == failed.question && f.closed.is_none())
                    {
                        f.closed = Some(detail.to_string());
                        f.next_report_ms = 0;
                    }
                });
            }
            self.report_closed_relays(&id);
            let term = self.with(&id, |s| s.term_card.clone()).flatten();
            if let Some((question, about)) = term {
                // Closed, or another dialog in its place (answered in the
                // terminal, and the next one asks), on two looks in a row
                // (one may catch a redraw halfway): the card's is gone, and
                // the next tick times the new one. A hint in place of its
                // footer, however long, is no close.
                let same = pane::still_shows(&screen, &about);
                let missed = self
                    .with(&id, |s| {
                        s.term_missed = if same { 0 } else { s.term_missed + 1 };
                        s.term_missed
                    })
                    .unwrap_or(0);
                if missed >= 2 {
                    self.with(&id, |s| {
                        if s.term_card.as_ref().is_some_and(|(q, _)| *q == question) {
                            s.term_card = None;
                        }
                        s.term_missed = 0;
                        s.dialog_since = None;
                    });
                    if self.settle_terminal(&id, &question) {
                        let stopped = self.stopped_lately(&id);
                        self.need_ended(
                            &question,
                            if stopped {
                                "stopped"
                            } else {
                                "closed_in_terminal"
                            },
                            None,
                        );
                        tracing::info!(%question, replaced = dialog.is_some(), "the terminal dialog went: terminal card withdrawn");
                        self.withdraw_card(&id, &question, WITHDRAW_IN_TERMINAL, None);
                        self.wake_after_terminal(&id);
                    }
                }
                continue;
            }
            // A dialog timed already, a hint in place of its footer: as read.
            let dialog = dialog.or_else(|| {
                self.with(&id, |s| {
                    s.dialog_since.as_ref().map(|(_, seen)| seen.clone())
                })
                .flatten()
                .filter(|seen| pane::still_shows(&screen, seen))
            });
            let Some(dialog) = dialog else {
                self.with(&id, |s| {
                    s.dialog_since = None;
                    // Gone for good, not a redraw caught halfway.
                    if pane::shows_prompt(&screen) && !pane::points_at_option(&screen) {
                        s.term_by_hand = None;
                    }
                });
                continue;
            };
            let now = now_ms();
            let due = self
                .with(&id, |s| {
                    s.none_beside &= !s.asks.is_empty();
                    let quiet = !at_work(s)
                        && no_card_about(s, &screen)
                        && s.failed_relays.iter().all(|f| f.closed.is_some())
                        && pane::account_question(&screen).is_none();
                    if !quiet {
                        s.dialog_since = None;
                        return false;
                    }
                    // The same dialog, as compared anywhere else: another
                    // option selected does not time it anew.
                    match &s.dialog_since {
                        Some((at, seen))
                            if pane::dialog_identity(seen) == pane::dialog_identity(&dialog) =>
                        {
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
            // The dialog of a call the person answered in the Chat already
            // (Claude Code asked for several at once, and shows them one by
            // one): that answer, not a card that sends them to the terminal.
            if let Some(dialog) = pane::permission_dialog(&screen)
                && let Some(asked) = self.answered_call(&id, &dialog)
                && let Some((decision, _)) = asked.answer.clone()
            {
                self.with(&id, |s| s.dialog_since = None);
                let (me, flight) = (self.clone(), InFlight::new(self, &id));
                tokio::spawn(async move {
                    let _flight = flight;
                    let (question, tool) = (&asked.question, &asked.tool);
                    if let Typed::Failed(why) = me
                        .answer_dialog(&id, question, tool, &asked.label, &decision, &pane, &dialog)
                        .await
                    {
                        tracing::warn!(session = %id, %question, %why, "an answer from the Chat could not be given to its dialog");
                        // A terminal card is next.
                        me.with(&id, |s| s.asked.retain(|a| a.question != *question));
                    }
                });
                continue;
            }
            // Its own options on the card, unless the Chat could not choose
            // among them before: then the terminal is all there is.
            let by_hand = self
                .with(&id, |s| s.term_by_hand.clone())
                .flatten()
                .is_some_and(|seen| seen == pane::dialog_identity(&dialog));
            let select = (!by_hand).then(|| pane::select(&screen)).flatten();
            let prefix = match select {
                Some(_) => TERM_CHOICE_PREFIX,
                None => TERM_PREFIX,
            };
            let question = format!("{prefix}{}", random_hex(6));
            let reason = if pane::permission_dialog(&dialog).is_some() {
                "permission prompt"
            } else {
                "dialog"
            };
            self.with(&id, |s| {
                s.term_card = Some((question.clone(), dialog.clone()));
                s.term_missed = 0;
                s.dialog_since = None;
            });
            tracing::info!(session = %id, %question, %reason, "Claude Code waits on a dialog with no card: terminal card");
            // A hook's card an earlier worker opened, whose hook did not ask
            // again: nothing answers it now, and the terminal card replaces it.
            let listed = self.open_asks(&id).await;
            // The dialog may have gone, or another taken its place, during
            // the call: the next tick looks at the screen as it is then.
            let still = pane::still_shows(&pane.screen(), &dialog);
            // A hook may have arrived during the call (whether it answered or
            // failed): its card is the one about this dialog, and no card is
            // withdrawn. Without the list, an earlier card may still be about
            // it: the next tick looks again.
            let orphans = match &listed {
                Ok(_) if !still => None,
                Ok(list) => self
                    .with(&id, |s| {
                        if at_work(s) || !no_card_about(s, &pane.screen()) {
                            return None;
                        }
                        let mut orphans = crate::cli::cards::orphan_cards(list);
                        orphans.retain(|q| s.asks.iter().all(|(a, _)| a != q));
                        Some(orphans)
                    })
                    .flatten(),
                Err(error) => {
                    tracing::warn!(%error, session = %id, "the open cards could not be listed; the terminal card waits");
                    None
                }
            };
            let Some(orphans) = orphans else {
                self.with(&id, |s| {
                    if s.term_card.as_ref().is_some_and(|(q, _)| *q == question) {
                        s.term_card = None;
                    }
                });
                continue;
            };
            for orphan in orphans {
                tracing::info!(question = %orphan, "withdrawing a card whose hook is gone");
                self.withdraw_card(&id, &orphan, WITHDRAW_HOOK_GONE, None);
            }
            self.need_opened(
                &id,
                &question,
                &reason.replace(' ', "_"),
                &dialog,
                select
                    .iter()
                    .flat_map(|s| s.options.iter().map(|o| o.label.clone()))
                    .collect(),
            );
            let me = self.clone();
            match select {
                Some(select) => {
                    let request = choice_card(&select);
                    tokio::spawn(async move {
                        me.run_choice_card(&id, &question, request, &dialog, &select)
                            .await
                    });
                }
                None => {
                    let request = terminal_card(reason, self.attach_of(&id).as_deref(), &dialog);
                    tokio::spawn(async move {
                        me.run_terminal_card(&id, &question, request, &dialog).await
                    });
                }
            }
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

    /// Ends the relay of the answered card `question` whose dialog went
    /// (`detail`): a Stop withdraws it `turn_stopped` (D113); a harness
    /// that keeps answered cards from being withdrawn gets `applied` with
    /// that detail, so the card and its Needs-you item stop asking for a
    /// retry; anything else is `applied` with what the terminal showed.
    /// True when the harness took it.
    async fn close_relay(&self, id: &str, question: &str, choice: &str, detail: &str) -> bool {
        if detail == WITHDRAW_TURN_STOPPED {
            let withdrawn = self
                .call(
                    "harness::ask::withdraw",
                    json!({ "session_id": id, "question_id": question, "reason": WITHDRAW_TURN_STOPPED }),
                    10_000,
                )
                .await;
            match withdrawn {
                Ok(_) => return true,
                Err(error) => {
                    tracing::info!(%error, %question, "an answered card cannot be withdrawn here; its relay says the turn stopped")
                }
            }
        }
        self.relay_state(id, question, "applied", choice, None, Some(detail))
            .await
    }

    /// How a dialog that closed since `at` (a failed relay's) went:
    /// `turn_stopped` when the person stopped the turn since, else what the
    /// terminal shows after it ([`terminal_outcome`]).
    fn closed_since(&self, id: &str, at: u64) -> &'static str {
        if self.with(id, |s| s.stopped_ms > at) == Some(true) {
            return WITHDRAW_TURN_STOPPED;
        }
        self.pane(id)
            .map(|pane| terminal_outcome(&pane.screen()))
            .unwrap_or(WITHDRAW_TURN_STOPPED)
    }

    /// The card `question` with the options of `dialog`: the one the person
    /// chooses is chosen in the terminal. One that cannot be, or an answer
    /// that is none of them (words of their own, the card turned down),
    /// leaves the dialog to the terminal card the next tick opens.
    async fn run_choice_card(
        self: Arc<Self>,
        id: &str,
        question: &str,
        request: Value,
        dialog: &str,
        select: &pane::Select,
    ) {
        let answer = self
            .open_card(id, question, request, crate::cli::hooks::Abort::default())
            .await;
        // No other card for this dialog while its answer goes in.
        let _flight = InFlight::new(&self, id);
        let held = self.with(id, |s| {
            let held = s.term_card.as_ref().is_some_and(|(q, _)| q == question);
            if held {
                s.term_card = None;
            }
            held
        });
        let Some(answer) = answer else {
            // The tick lets go of a card whose dialog closed; one it still
            // held never opened: the harness took no such card.
            if held == Some(true) {
                self.need_ended(question, "failed", None);
                self.with(id, |s| {
                    // One refused beside another opens once that one is gone.
                    if !s.none_beside {
                        s.term_by_hand = Some(pane::dialog_identity(dialog));
                    }
                });
            }
            return;
        };
        if answer.cancelled {
            self.need_ended(question, "stopped", None);
            return;
        }
        let answer = crate::cli::turns::card_answer_json(&answer);
        let chosen = crate::cli::ask::chosen(&answer)
            .and_then(|label| select.options.iter().find(|o| o.label == label));
        let Some(choice) = chosen else {
            tracing::info!(session = %id, %question, "none of the dialog's options was chosen; the terminal is left");
            self.need_ended(question, "turned_down", None);
            self.with(id, |s| s.term_by_hand = Some(pane::dialog_identity(dialog)));
            if !crate::cli::js::truthy(answer.get("dismissed")) {
                self.notice(
                    id,
                    "Claude Code's question takes only one of its options, so nothing was typed. Choose one in its terminal, or stop the turn.",
                )
                .await;
            }
            return;
        };
        match self.choose_option(id, dialog, choice).await {
            Typed::Given => {
                tracing::info!(session = %id, %question, "the option chosen in the Chat was chosen in the terminal");
                self.need_ended(question, "chosen_in_chat", Some(&choice.label));
            }
            Typed::Gone => {
                self.need_ended(question, "closed_in_terminal", None);
                self.notice(
                    id,
                    &format!(
                        "Claude Code's question closed before \"{}\" arrived, so nothing was chosen.",
                        choice.label
                    ),
                )
                .await;
            }
            Typed::Failed(why) => {
                tracing::warn!(session = %id, %question, %why, "an option chosen in the Chat could not be chosen in the terminal");
                self.need_ended(question, "failed", Some(&choice.label));
                self.with(id, |s| s.term_by_hand = Some(pane::dialog_identity(dialog)));
                self.notice(
                    id,
                    &format!(
                        "\"{}\" could not be chosen in Claude Code's terminal ({why}). Choose it there: {}",
                        choice.label,
                        self.attach_of(id).as_deref().unwrap_or("claude attach")
                    ),
                )
                .await;
            }
        }
    }

    /// Held while a dialog gets its answer: no launch, and no other answer.
    /// None for a launch that waits for the prompt: it holds the lock, and
    /// types nothing until this dialog is gone.
    pub(crate) async fn typing_lock(
        &self,
        id: &str,
    ) -> Result<Option<tokio::sync::OwnedMutexGuard<()>>, String> {
        let until = now_ms() + LOCK_MS;
        loop {
            match self.with(id, |s| (s.ready_wait, s.launching.clone())) {
                None => return Err("the conversation is gone".into()),
                Some((true, _)) => return Ok(None),
                Some((false, lock)) => {
                    // Looked at again: it may come to wait for the prompt.
                    let look = Duration::from_millis(WATCH_MS);
                    match tokio::time::timeout(look, lock.lock_owned()).await {
                        Ok(held) => return Ok(Some(held)),
                        Err(_) if now_ms() >= until => return Err("the session was busy".into()),
                        Err(_) => {}
                    }
                }
            }
        }
    }

    /// Chooses `choice` in `dialog`, only while the terminal shows it whole.
    async fn choose_option(&self, id: &str, dialog: &str, choice: &pane::Choice) -> Typed {
        let Some(pane) = self.pane(id) else {
            return Typed::Failed("no terminal is attached".into());
        };
        let _launching = match self.typing_lock(id).await {
            Ok(lock) => lock,
            Err(why) => return Typed::Failed(why),
        };
        let identity = pane::dialog_identity(dialog);
        let same = |screen: &str| {
            pane::open_dialog(screen).is_some_and(|d| pane::dialog_identity(&d) == identity)
        };
        // A redraw caught halfway, or a hint over its footer, hides it a while.
        let until = now_ms() + DRAW_MS;
        while !same(&pane.screen()) {
            if now_ms() >= until {
                return if pane::still_shows(&pane.screen(), dialog) {
                    Typed::Failed("its dialog could not be read whole".into())
                } else {
                    Typed::Gone
                };
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if let Err(why) = choose(&pane, &choice.label, |o| o == choice.drawn, DOWN, same).await {
            return Typed::Failed(why);
        }
        let until = now_ms() + DRAW_MS;
        while pane::still_shows(&pane.screen(), dialog) {
            if now_ms() >= until {
                return Typed::Failed("its dialog did not close".into());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Typed::Given
    }

    async fn run_terminal_card(
        self: Arc<Self>,
        id: &str,
        question: &str,
        request: Value,
        dialog: &str,
    ) {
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
        if chosen.as_deref() == Some(TERM_DONE) {
            self.need_ended(question, "answered_in_terminal", None);
        }
        if chosen.as_deref() == Some(TERM_STOP) {
            self.need_ended(question, "stopped", None);
            let Some(pane) = self.pane(id) else {
                return;
            };
            // Escape only for the dialog the card is about, read whole:
            // another one (drawn since) gets nothing pressed. A hint in place
            // of its footer, or a redraw caught halfway, hides it a while.
            // What it did is said untagged: a notice tagged with the card is
            // hidden by an app that shows the card's relay state instead, and
            // a terminal card has none.
            let asking = pane::dialog_identity(dialog);
            let until = now_ms() + DRAW_MS;
            let shown = loop {
                let shown = pane::open_dialog(&pane.screen()).map(|d| pane::dialog_identity(&d));
                if shown.as_deref() == Some(asking.as_str()) || now_ms() >= until {
                    break shown;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            };
            match shown {
                Some(shown) if shown == asking => {
                    tracing::info!(session = %id, "terminal card: stopping the turn");
                    // A launch that still owes the Chat's message (the card
                    // opened while it waited for the prompt) types nothing:
                    // marked before Escape, which may show the prompt.
                    let dropped = self.forget_behind(id, "stopped");
                    let owed = self
                        .with(id, |s| {
                            let turn = s
                                .turn
                                .as_mut()
                                .filter(|t| !t.stopping && (t.untyped || dropped > 0))?;
                            turn.stopping = true;
                            s.stopped_ms = now_ms();
                            Some(turn.id.clone())
                        })
                        .flatten();
                    let pressed = pane.escape();
                    // Ended first: a slow notice never holds the turn past
                    // the launch's deadline.
                    if let Some(turn) = owed {
                        self.end_turn_of(id, Some(&turn), "cancelled", json!({}), false)
                            .await;
                    }
                    if dropped > 0 {
                        self.notice(id, crate::cli::behind::STOPPED).await;
                    }
                    if let Err(error) = pressed {
                        tracing::warn!(%error, "pressing Escape for a terminal card failed");
                        let line = format!(
                            "Claude Code's terminal did not take Stop, so its dialog may still wait. Answer it there: {}",
                            self.attach_of(id).as_deref().unwrap_or("claude attach")
                        );
                        self.notice(id, &line).await;
                    }
                }
                Some(_) => {
                    tracing::info!(session = %id, "terminal card: another dialog shows; nothing pressed");
                    let line = format!(
                        "Claude Code shows another dialog in its terminal now, so Stop pressed nothing. Answer it there: {}",
                        self.attach_of(id).as_deref().unwrap_or("claude attach")
                    );
                    self.notice(id, &line).await;
                }
                None => {
                    // Answered in the terminal before Stop came, or still
                    // hidden: the person hears that nothing was pressed.
                    let gone = !pane::still_shows(&pane.screen(), dialog);
                    tracing::info!(session = %id, gone, "terminal card: its dialog does not show; nothing pressed");
                    let line = if gone {
                        "Claude Code's dialog closed before Stop arrived, so Stop pressed nothing; stop the conversation from the Chat if it should not go on.".to_string()
                    } else {
                        format!(
                            "Claude Code's dialog could not be read whole, so Stop pressed nothing. Answer it there: {}",
                            self.attach_of(id).as_deref().unwrap_or("claude attach")
                        )
                    };
                    self.notice(id, &line).await;
                }
            }
        }
        // "Done": the next tick looks again, and opens a card again when the
        // dialog still waits.
    }
}

pub const TERM_DONE: &str = "Done";
pub const TERM_STOP: &str = "Stop the turn";

/// The card for a dialog Claude Code waits on with no card, with the
/// dialog's own options: a question every app can answer.
pub fn choice_card(select: &pane::Select) -> Value {
    let clean = |text: &str, multiline| crate::cli::labels::sanitize(text, multiline);
    // Its rules are drawing; a hint at the right end of its header is about
    // the terminal's keys.
    let lines: Vec<String> = select
        .text
        .lines()
        .map(|l| clean(l, false))
        .map(|l| match l.split_once("    ") {
            Some((words, hint)) if hint.contains("ctrl+") => words.trim_end().to_string(),
            _ => l,
        })
        .filter(|l| l.chars().any(char::is_alphanumeric))
        .collect();
    let options: Vec<Value> = select
        .options
        .iter()
        .map(|o| match &o.description {
            Some(all) => json!({ "label": o.label, "description": clean(all, false) }),
            None => json!({ "label": o.label }),
        })
        .collect();
    json!({
        "questions": [{
            "header": "Claude Code",
            "question": lines.join("\n"),
            "multi_select": false,
            "options": options,
        }],
        "about": { "class": "security", "why": crate::cli::js::clip(lines.first().map(String::as_str).unwrap_or("A dialog"), 200) },
    })
}

/// How a failed relay whose dialog closed ended, as its need says it.
fn need_outcome(detail: &str) -> &'static str {
    if detail == WITHDRAW_TURN_STOPPED {
        "stopped"
    } else {
        "closed_in_terminal"
    }
}

/// The card for a dialog Claude Code waits on with no card (contract §3).
pub fn terminal_card(reason: &str, attach: Option<&str>, dialog: &str) -> Value {
    let lines: Vec<String> = dialog
        .lines()
        .map(|l| {
            let clean = crate::cli::labels::sanitize(l, false);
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

/// Whether the permission dialog `dialog` closes once answered.
async fn closes(pane: &Pane, dialog: &str) -> bool {
    let asking = pane::dialog_identity(dialog);
    let until = now_ms() + DRAW_MS;
    loop {
        if shown_identity(pane).as_deref() != Some(asking.as_str()) {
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
    use crate::cli::permission::{ALLOW_ONCE, DENY};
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
    /// options ("three": three, as for a command), and follows the keys:
    /// `b` blinks the `●` above the dialog's frame; `d` draws a hint in
    /// place of its footer, `c` blanks the screen and `t` tears a row (a
    /// redraw caught halfway), each until the next key; `x` draws what
    /// `held` names.
    fn worker(root: &Path) -> Arc<Worker> {
        let script = format!(
            r#"#!/bin/bash
echo "${{CLAUDE_CONFIG_DIR:--}} $*" >> '{calls}'
case "$1" in
agents) echo '[{{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"waiting","waitingFor":"permission prompt","state":"blocked"}}]' ;;
attach)
  stty raw -echo 2>/dev/null
  prompt() {{ printf '\033[?2004h\033[2J\033[H⏺ done\r\n'; [ -e '{root}/busy' ] && printf '✻ Working… (3s)\r\n'; printf '────────────────────────────────────────\r\n❯ \r\n────────────────────────────────────────\r\n? for shortcuts\r\n'; }}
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
  bullet='●'
  draw() {{
    case "$tool" in 'Bash command'*|*' file'*) first=$'\r\n' ;; *) first=$' Tool use\r\n' ;; esac
    printf '\033[2J\033[H%s Calling…\r\n────────────────────────────────────────\r\n%s %s\r\n\r\n Do you want to proceed?\r\n' "$bullet" "$first" "$tool"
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
      rest=''; read -rsn2 -t 0.3 rest
      [ -z "$rest" ] && echo escape >> '{calls}'
      case "$rest" in '[B') [ $sel -lt $((n-1)) ] && sel=$((sel+1));; '[A') [ $sel -gt 0 ] && sel=$((sel-1));; esac
    elif [ "$k" = b ]; then
      if [ "$bullet" = '●' ]; then bullet=' '; else bullet='●'; fi
      printf '\033[1;1H%s' "$bullet"; continue
    elif [ "$k" = d ]; then
      printf '\033[%s;1H\033[2K ctrl+d again to cancel' $((n+8)); continue
    elif [ "$k" = c ]; then
      printf '\033[2J'; continue
    elif [ "$k" = t ]; then
      printf '\033[4;1H\033[2K torn row'; continue
    elif [ "$k" = x ]; then
      tool=$(cat '{root}/held')
      if [ -e '{root}/three' ]; then n=3; else n=2; fi
    elif [ -z "$k" ] || [ "$k" = $'\r' ]; then
      if [ -e '{root}/stuck' ]; then echo "ignored $(opt $sel)" >> '{calls}'; draw $sel; continue; fi
      echo "chose $(opt $sel)" >> '{calls}'; rm -f '{root}/held'; o=$(opt $sel); prompt
      case "$o" in No*) printf '  ⎿  Interrupted · What should Claude do instead?\r\n' ;; esac
      said=''
      while IFS= read -rsn1 -t 8 k; do
        if [ -n "$k" ] && [ "$k" != $'\r' ]; then said="$said$k"; continue; fi
        # A line break inside a paste (`pane::typed_text`) is no Enter.
        case "$said" in *'[201~'*) ;; *'[200~'*) continue ;; esac
        said=${{said#*200~}}; echo "typed ${{said%$'\033'*}}" >> '{calls}'; said=''
      done
      exit 0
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

    /// Attaches, and waits for the fake's dialog or prompt drawn whole
    /// (their last lines): a dialog's identity is read from all of it.
    async fn attached(w: &Arc<Worker>) {
        let pane = w.attach("c1", "ab12cd34").await.unwrap();
        let until = now_ms() + 3_000;
        while now_ms() < until && {
            let screen = pane.screen();
            !screen.contains("esc to cancel") && !screen.contains("? for shortcuts")
        } {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Waits until the relay reports the tick sent off have ended.
    async fn reports_sent(w: &Arc<Worker>) {
        let end = now_ms() + 5_000;
        loop {
            tokio::time::sleep(Duration::from_millis(20)).await;
            let pending = w.with("c1", |s| {
                s.failed_relays.iter().any(|f| f.next_report_ms == u64::MAX)
            });
            if pending != Some(true) {
                return;
            }
            assert!(now_ms() < end, "a relay report never ended");
        }
    }

    /// Waits until the session's screen shows `text` (a redraw under load).
    async fn drawn(w: &Arc<Worker>, text: &str) {
        let pane = w.pane("c1").unwrap();
        until(text, || pane.screen().contains(text)).await;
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
                w.raised_dialog("c1", TOOL, &json!({})),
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

    // Prevents: "Allow once" said to be applied while Claude Code 2.1.356
    // still asked, and a terminal card sending the person there: its dialog
    // had the tool's title ("Read this artifact"), not its name
    // (read_shared_artifact, 2026-12-22).
    #[tokio::test]
    async fn a_dialog_under_the_tool_s_title_gets_the_answer_of_its_call_only() {
        let rule = "\u{254C}".repeat(40);
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        for (slug, chosen) in [("0000-demo", vec!["chose Yes"]), ("1111-other", vec![])] {
            std::fs::write(
                root.join("held"),
                format!(
                    "Claude Artifacts — Read this artifact Tool: (MCP)\r\n{rule}\r\n slug: \"{slug}\"\r\n limit: 60\r\n{rule}\r\n About the Claude Artifacts — Read this artifact Tool:"
                ),
            )
            .unwrap();
            let _ = std::fs::remove_file(root.join("calls"));
            let w = worker(root);
            attached(&w).await;
            let input = json!({ "slug": "0000-demo", "limit": 60 });
            w.relay_permission(
                "c1",
                "cc_p_1",
                SHARED,
                "Read shared artifact",
                Decision::AllowOnce,
                w.raised_dialog("c1", SHARED, &input),
            )
            .await;
            assert_eq!(chose(root), chosen, "{slug}");
            w.stop();
        }
    }

    const SHARED: &str = "mcp__claude-artifacts__read_shared_artifact";

    /// What Claude Code 2.1.356 draws for [`SHARED`], or another tool of the
    /// server with a title, called with `slug`.
    fn titled(slug: &str) -> String {
        let rule = "\u{254C}".repeat(40);
        format!(
            "Claude Artifacts — Read this artifact Tool: (MCP)\r\n{rule}\r\n slug: \"{slug}\"\r\n{rule}\r\n About the Claude Artifacts — Read this artifact Tool:"
        )
    }

    /// Claude Code asked for `tool` with `slug` in the card `question`, which
    /// got `answer`, or waits.
    fn asked(w: &Worker, question: &str, tool: &str, slug: &str, answer: Option<Decision>) {
        w.note_asked("c1", question, tool, &json!({ "slug": slug }), "Read it");
        if let Some(decision) = answer {
            w.note_answered("c1", question, &decision);
        }
    }

    /// Ticks until the dialog is answered or a terminal card opens; whether
    /// one did.
    async fn ticked(w: &Arc<Worker>, root: &Path) -> bool {
        let end = now_ms() + 8_000;
        loop {
            w.terminal_tick().await;
            if w.with("c1", |s| s.term_card.is_some()) == Some(true) {
                return true;
            }
            if !chose(root).is_empty() {
                until("the answer ended", || {
                    w.with("c1", |s| s.hooks_in_flight) == Some(0)
                })
                .await;
                return false;
            }
            assert!(now_ms() < end, "neither an answer nor a terminal card");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    // Prevents: an Allow given to the dialog of a call the person denied, or
    // has not answered: Claude Code asks for several calls at once, and two
    // tools of a server called with the same arguments read the same.
    #[tokio::test]
    async fn a_dialog_two_calls_may_have_raised_gets_no_answer_unless_both_got_it() {
        let deny = || Some(Decision::Deny { message: None });
        for (other, slug, chosen) in [
            (deny(), "0000-demo", false),
            (None, "0000-demo", false),
            (Some(Decision::AllowOnce), "0000-demo", true),
            // Another call, whatever its answer.
            (deny(), "1111-other", true),
        ] {
            let what = format!("{other:?} {slug}");
            let root = tempfile::tempdir().unwrap();
            let root = root.path();
            let w = worker(root);
            std::fs::write(root.join("held"), titled("0000-demo")).unwrap();
            attached(&w).await;
            asked(
                &w,
                "cc_p_0",
                "mcp__claude-artifacts__read_notes",
                slug,
                other,
            );
            asked(&w, "cc_p_1", SHARED, "0000-demo", Some(Decision::AllowOnce));
            let raised = w.raised_dialog("c1", SHARED, &json!({ "slug": "0000-demo" }));
            assert_eq!(raised.is_some(), chosen, "{what}");
            w.relay_permission(
                "c1",
                "cc_p_1",
                SHARED,
                "Read it",
                Decision::AllowOnce,
                raised,
            )
            .await;
            if chosen {
                assert_eq!(chose(root), ["chose Yes"], "{what}");
            } else {
                assert!(ticked(&w, root).await, "{what}");
                assert_eq!(chose(root), Vec::<String>::new(), "{what}");
            }
            w.stop();
        }
    }

    // Prevents: a call answered in the Chat asking again in a terminal card:
    // Claude Code asked for two at once, and drew the second's dialog once
    // the first's closed, after both answers (tier 2, 2.1.356).
    #[tokio::test]
    async fn a_dialog_drawn_after_its_answer_gets_it() {
        for (answer, choice) in [
            (Decision::AllowOnce, "chose Yes"),
            (Decision::Deny { message: None }, "chose No"),
        ] {
            let root = tempfile::tempdir().unwrap();
            let root = root.path();
            let w = worker(root);
            std::fs::write(root.join("held"), titled("0000-demo")).unwrap();
            attached(&w).await;
            asked(&w, "cc_p_1", SHARED, "0000-demo", Some(answer));
            assert!(!ticked(&w, root).await);
            assert_eq!(chose(root), [choice]);
            // Once: the same call again has a card of its own.
            assert_eq!(w.with("c1", |s| s.asked.len()), Some(0));
            w.stop();
        }
        // One that does not close when answered: the terminal card.
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), titled("0000-demo")).unwrap();
        std::fs::write(root.join("stuck"), "").unwrap();
        attached(&w).await;
        asked(&w, "cc_p_1", SHARED, "0000-demo", Some(Decision::AllowOnce));
        assert!(ticked(&w, root).await);
        w.stop();
    }

    // Prevents: an answer waiting for every other card of the turn.
    #[tokio::test]
    async fn an_answer_reaches_its_dialog_while_another_calls_card_waits() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), titled("0000-demo")).unwrap();
        attached(&w).await;
        asked(&w, "cc_p_1", SHARED, "0000-demo", Some(Decision::AllowOnce));
        asked(&w, "cc_p_2", SHARED, "1111-other", None);
        w.with("c1", |s| {
            s.asks.push((
                "cc_p_2".into(),
                crate::cli::sess::Pending {
                    request: json!({}),
                    tx: None,
                },
            ))
        });
        let input = json!({ "slug": "0000-demo" });
        let outcome = w
            .relay_permission(
                "c1",
                "cc_p_1",
                SHARED,
                "Read it",
                Decision::AllowOnce,
                w.raised_dialog("c1", SHARED, &input),
            )
            .await;
        assert_eq!(outcome, Relayed::Applied("allowed".into()));
        assert_eq!(chose(root), ["chose Yes"]);
        w.stop();
    }

    // Prevents: the third of three calls asked for at once, answered while
    // the dialog of the second waits for its answer, taken for the one that
    // dialog asks about: its relay failed, and neither went on (PR #2554
    // review).
    #[tokio::test]
    async fn a_third_calls_answer_leaves_the_seconds_dialog_to_its_own() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        // A tool whose name shows.
        let named = titled("1111-other").replace("Read this artifact", "Read All Comments");
        std::fs::write(root.join("held"), named).unwrap();
        attached(&w).await;
        asked(&w, "cc_p_2", TOOL, "1111-other", Some(Decision::AllowOnce));
        let deny = Decision::Deny { message: None };
        asked(&w, "cc_p_3", TOOL, "2222-third", Some(deny.clone()));
        let raised = w.raised_dialog("c1", TOOL, &json!({ "slug": "2222-third" }));
        assert_eq!(raised, None);
        let outcome = w
            .relay_permission("c1", "cc_p_3", TOOL, "Read it", deny, raised)
            .await;
        assert_eq!(outcome, Relayed::Applied("denied".into()));
        assert_eq!(chose(root), Vec::<String>::new());
        assert!(!ticked(&w, root).await, "a terminal card");
        assert_eq!(chose(root), ["chose Yes"]);
        w.stop();
    }

    /// The dialog of the Bash call `command` of a sub-agent, as Claude Code
    /// 2.1.358 draws it: more than one line, each after a `│`.
    fn bash(command: &str) -> String {
        let rule = "\u{254C}".repeat(40);
        let rows = match command.lines().count() {
            1 => format!(" {command}"),
            _ => command
                .lines()
                .map(|l| format!(" │ {l}"))
                .collect::<Vec<_>>()
                .join("\r\n"),
        };
        format!(
            "Bash command · from the general-purpose agent\r\n Run it\r\n{rule}\r\n{rows}\r\n{rule}\r\n Runs in /home/dev/acme-web"
        )
    }

    /// Claude Code asked for the Bash call `command` in the card `question`,
    /// which got `answer`, or waits with its hook.
    fn asked_bash(w: &Arc<Worker>, question: &str, command: &str, answer: Option<Decision>) {
        w.note_asked(
            "c1",
            question,
            "Bash",
            &json!({ "command": command, "description": "Run it" }),
            "Run it",
        );
        match answer {
            Some(decision) => w.note_answered("c1", question, &decision),
            None => {
                w.with("c1", |s| {
                    s.hooks_in_flight += 1;
                    s.asks.push((
                        question.into(),
                        crate::cli::sess::Pending {
                            request: json!({}),
                            tx: None,
                        },
                    ))
                });
            }
        }
    }

    // Prevents: "Claude Code didn't take your answer" for a command that ran:
    // two sub-agents asked, and the dialog of the other's command, which had
    // no card, was taken for the one answered (2026-12-24).
    #[tokio::test]
    async fn an_answer_is_not_said_refused_for_another_commands_dialog() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), bash("rm -rf build")).unwrap();
        attached(&w).await;
        // The other one's hook gave up; asked for, or never known here.
        for known in [true, false] {
            crate::cli::worker::tests_support::record_calls(&w);
            w.with("c1", |s| s.asked.clear());
            if known {
                asked_bash(&w, "cc_p_2", "rm -rf build", Some(Decision::AllowOnce));
                w.with("c1", |s| s.asked[0].answer = None);
            }
            let command = "npm test -- billing";
            asked_bash(&w, "cc_p_1", command, Some(Decision::AllowOnce));
            let raised = w.raised_dialog("c1", "Bash", &json!({ "command": command }));
            assert_eq!(raised, None);
            let outcome = w
                .relay_permission(
                    "c1",
                    "cc_p_1",
                    "Bash",
                    "Run the tests",
                    Decision::AllowOnce,
                    raised,
                )
                .await;
            assert_eq!(outcome, Relayed::Applied("allowed".into()));
            let states: Vec<String> = relays(&w).into_iter().map(|r| r.0).collect();
            assert_eq!(states, ["applying", "applied"]);
            assert!(crate::cli::worker::tests_support::notices(&w).is_empty());
            assert_eq!(w.with("c1", |s| s.failed_relays.len()), Some(0));
        }
        assert_eq!(chose(root), Vec::<String>::new());
        w.stop();
    }

    // Prevents: a dialog no card is about left to the terminal for as long as
    // another call's card waits (hours, 2026-12-24); and a second
    // card for a dialog the waiting card is about, or may be.
    #[tokio::test]
    async fn a_dialog_with_no_card_gets_one_while_another_calls_card_waits() {
        for (waits, shown, card) in [
            ("npm test -- billing", bash("rm -rf build"), true),
            ("rm -rf build\nls", bash("rm -rf dist\nls"), true),
            // Its own, as one row and as several.
            ("rm -rf build", bash("rm -rf build"), false),
            ("rm -rf build\nls", bash("rm -rf build\nls"), false),
            // Not all there: a command longer than the screen.
            ("npm test", "Bash command".to_string(), false),
            // An MCP call's, of a server whose words are its own.
            ("npm test", titled("0000-demo"), true),
        ] {
            let root = tempfile::tempdir().unwrap();
            let root = root.path();
            let w = worker(root);
            crate::cli::worker::tests_support::reply(&w, "harness::ask::list", |_| {
                json!({ "entries": [
                    { "question_id": "cc_p_1", "state": "open" },
                    { "question_id": "cc_p_old", "state": "open" },
                ] })
            });
            std::fs::write(root.join("held"), &shown).unwrap();
            attached(&w).await;
            asked_bash(&w, "cc_p_1", waits, None);
            for _ in 0..8 {
                w.terminal_tick().await;
                tokio::time::sleep(Duration::from_millis(TERM_AFTER_MS / 4)).await;
            }
            assert_eq!(
                w.with("c1", |s| s.term_card.is_some()),
                Some(card),
                "{waits}: {shown}"
            );
            // The card that waits stays; one no hook waits on goes.
            assert_eq!(w.with("c1", |s| s.asks[0].0.clone()), Some("cc_p_1".into()));
            let gone: Vec<Value> = crate::cli::worker::tests_support::calls(&w)
                .into_iter()
                .filter(|(f, _)| f == "harness::ask::withdraw")
                .map(|(_, p)| p["question_id"].clone())
                .collect();
            let old = vec![json!("cc_p_old")];
            assert_eq!(gone, if card { old } else { vec![] }, "{waits}: {shown}");
            w.stop();
        }
    }

    // Prevents: a harness that opens no card beside one that waits asked for
    // one every few seconds, and the dialog left without its options once the
    // other card is answered.
    #[tokio::test]
    async fn a_card_refused_beside_another_opens_once_that_one_is_gone() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        crate::cli::worker::tests_support::reply(
            &w,
            "harness::status",
            |_| json!({ "status": "completed", "turn_id": "t1" }),
        );
        crate::cli::worker::tests_support::reply(
            &w,
            "harness::ask::open",
            |_| json!({ "__error": "stale_turn: not the running turn" }),
        );
        std::fs::write(root.join("held"), bash("rm -rf build")).unwrap();
        attached(&w).await;
        asked_bash(&w, "cc_p_1", "npm test", None);
        let opened = |w: &Worker| {
            crate::cli::worker::tests_support::calls(w)
                .into_iter()
                .filter(|(f, _)| f == "harness::ask::open")
                .count()
        };
        for _ in 0..20 {
            w.terminal_tick().await;
            tokio::time::sleep(Duration::from_millis(TERM_AFTER_MS / 4)).await;
        }
        assert_eq!(opened(&w), 1);
        assert_eq!(w.with("c1", |s| s.term_by_hand.clone()), Some(None));
        // Answered: the dialog gets the card with its options.
        crate::cli::worker::tests_support::reply(&w, "harness::ask::open", |_| json!({}));
        w.with("c1", |s| {
            s.asks.clear();
            s.hooks_in_flight = 0;
            s.turn = Some(crate::cli::sess::Turn::new("t2", now_ms()));
        });
        let question = terminal_card_opened(&w).await;
        assert!(question.starts_with(TERM_CHOICE_PREFIX), "{question}");
        assert_eq!(opened(&w), 2);
        w.stop();
    }

    // Prevents: a card opened for a dialog whose hook is only on its way, or
    // while an answer goes in, with another card waiting.
    #[tokio::test]
    async fn a_hook_with_no_card_yet_holds_back_the_terminal_card() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), bash("rm -rf build")).unwrap();
        attached(&w).await;
        asked_bash(&w, "cc_p_1", "npm test", None);
        let flight = InFlight::new(&w, "c1");
        for _ in 0..8 {
            w.terminal_tick().await;
            tokio::time::sleep(Duration::from_millis(TERM_AFTER_MS / 4)).await;
        }
        assert_eq!(w.with("c1", |s| s.term_card.is_some()), Some(false));
        drop(flight);
        assert!(ticked(&w, root).await);
        w.stop();
    }

    // Prevents: a waiting card withdrawn, answered in the terminal, when
    // another command's dialog closes there.
    #[tokio::test]
    async fn another_commands_dialog_is_not_the_cards() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        asked_bash(&w, "cc_p_1", "rm -rf build", None);
        let dialog = |command: &str| bash(command).replace('\r', "");
        let about = |shown: &str| {
            let call = json!({ "command": "rm -rf build", "description": "Run it" });
            w.may_be_about("c1", &dialog(shown), "Bash", &call)
        };
        assert!(about("rm -rf build"));
        assert!(!about("rm -rf dist"));
        w.stop();
    }

    // Prevents: "Claude Code didn't take your answer" staying in Needs you
    // for good after the worker started again: what it was to type went with
    // the one before, and Try again answered not_found (a restart,
    // 2026-12-24).
    #[tokio::test]
    async fn the_failed_answers_an_earlier_worker_left_are_closed() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), bash("rm -rf build")).unwrap();
        w.with("c1", |s| s.bg = Some("ab12cd34".into()));
        let item = |kind: &str, session: &str, question: &str| json!({ "kind": kind, "session_id": session, "ref": { "question_id": question } });
        let items = json!({ "items": [
            item("relay_failed", "c1", "cc_p_left"),
            item("relay_failed", "c1", "cc_p_mine"),
            item("relay_failed", "c1", "cc_msg_held"),
            item("relay_failed", "another", "cc_p_left"),
            item("permission", "c1", "cc_p_waits"),
        ] });
        crate::cli::worker::tests_support::reply(&w, "harness::needs-you::list", move |_| {
            items.clone()
        });
        w.keep_failed(
            "c1",
            FailedRelay {
                question: "cc_p_mine".into(),
                tool: "Bash".into(),
                label: "Run it".into(),
                decision: Decision::AllowOnce,
                at_ms: now_ms(),
                dialog: Some("its dialog".into()),
                closed: None,
                reports: 0,
                next_report_ms: 0,
            },
        );
        let reported = |w: &Worker| -> Vec<Value> {
            crate::cli::worker::tests_support::calls(w)
                .into_iter()
                .filter(|(f, _)| f == "harness::ask::relay")
                .map(|(_, p)| p)
                .collect()
        };
        assert!(w.close_left_relays(None).await);
        // Its choice is not known here: the harness keeps its own.
        let left = json!({
            "session_id": "c1", "question_id": "cc_p_left",
            "state": "applied", "detail": CLOSED_IN_TERMINAL,
        });
        assert_eq!(reported(&w), std::slice::from_ref(&left));
        // Its dialog may still wait: the tick has the screen to look at.
        assert!(w.pane("c1").is_some());
        // Try again on one, before the start came to it.
        crate::cli::worker::tests_support::record_calls(&w);
        assert_eq!(
            w.retry_relay("c1", "cc_p_left").await.unwrap(),
            json!({ "state": "applied" })
        );
        assert_eq!(reported(&w), [left]);
        let missing = w.retry_relay("c1", "cc_p_none").await.unwrap_err();
        assert!(missing.to_string().contains("not_found"), "{missing}");
        w.stop();
    }

    // Prevents: a dialog that shows another call taken for the card's own by
    // the tool's name: its close withdrew a card that still waited (PR #2554
    // review).
    #[tokio::test]
    async fn another_calls_dialog_is_not_the_cards() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        w.with("c1", |s| s.asked.clear());
        asked(&w, "cc_p_1", TOOL, "0000-demo", None);
        asked(&w, "cc_p_2", TOOL, "1111-other", None);
        let shown = titled("0000-demo").replace("Read this artifact", "Read All Comments");
        let of = |slug: &str| w.may_be_about("c1", &shown, TOOL, &json!({ "slug": slug }));
        assert!(of("0000-demo"));
        assert!(!of("1111-other"));
        w.stop();
    }

    // Prevents: a call whose card is about to open forgotten, so that its
    // dialog got the answer of another that reads the same (PR #2554 review).
    #[tokio::test]
    async fn a_call_whose_card_is_not_open_yet_is_kept() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        attached(&w).await;
        let flight = InFlight::new(&w, "c1");
        asked(&w, "cc_p_1", SHARED, "0000-demo", None);
        w.terminal_tick().await;
        assert_eq!(w.with("c1", |s| s.asked.len()), Some(1));
        w.with("c1", |s| {
            s.asks.push((
                "cc_p_9".into(),
                crate::cli::sess::Pending {
                    request: json!({}),
                    tx: None,
                },
            ))
        });
        assert!(w.untold_waits("c1"));
        w.with("c1", |s| s.asks.clear());
        drop(flight);
        w.terminal_tick().await;
        assert_eq!(w.with("c1", |s| s.asked.len()), Some(0));
        w.stop();
    }

    // Prevents: a call that ended lending its answer to a later one.
    #[tokio::test]
    async fn an_answered_call_is_forgotten_once_the_prompt_shows() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        attached(&w).await;
        asked(&w, "cc_p_1", SHARED, "0000-demo", Some(Decision::AllowOnce));
        w.terminal_tick().await;
        assert_eq!(w.with("c1", |s| s.asked.len()), Some(1), "just answered");
        tokio::time::sleep(Duration::from_millis(TERM_AFTER_MS + 50)).await;
        w.terminal_tick().await;
        assert_eq!(w.with("c1", |s| s.asked.len()), Some(0));
        w.stop();
    }

    /// The transcript's line of a call of `tool` with `slug`, then its end.
    async fn called(w: &Arc<Worker>, call: &str, tool: &str, slug: &str) {
        w.on_assistant(
            "c1",
            &json!({ "type": "assistant", "uuid": call, "message": {
                "id": format!("m_{call}"), "role": "assistant", "model": "claude-opus-5-6",
                "content": [{ "type": "tool_use", "id": call, "name": tool, "input": { "slug": slug } }],
            } }),
        )
        .await;
    }

    async fn call_over(w: &Arc<Worker>, call: &str) {
        let over = json!([{ "type": "tool_result", "tool_use_id": call, "content": "done" }]);
        w.on_tool_results("c1", &over).await;
    }

    // Prevents: "Allow once" for a call that ran given to a later one that
    // reads the same, whose hook never came (PR #2554 review, CWE-863).
    #[tokio::test]
    async fn the_answer_of_a_call_that_ended_is_not_lent_to_the_next() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        crate::cli::worker::tests_support::record_calls(&w);
        called(&w, "toolu_1", SHARED, "0000-demo").await;
        asked(&w, "cc_p_1", SHARED, "0000-demo", Some(Decision::AllowOnce));
        assert_eq!(w.with("c1", |s| s.open_calls.len()), Some(1));
        call_over(&w, "toolu_1").await;
        assert_eq!(
            w.with("c1", |s| (s.open_calls.len(), s.asked.len())),
            Some((0, 0))
        );
        called(&w, "toolu_2", SHARED, "0000-demo").await;
        std::fs::write(root.join("held"), titled("0000-demo")).unwrap();
        attached(&w).await;
        assert!(ticked(&w, root).await, "a card asks");
        assert!(chose(root).is_empty());
        w.stop();
    }

    // Prevents: the same, for a call made along with the one answered (or
    // another tool's, called with the same) whose hook comes late.
    #[tokio::test]
    async fn an_answer_waits_while_its_dialog_may_be_of_a_call_not_asked_about() {
        for tool in [SHARED, "mcp__claude-artifacts__delete_artifact"] {
            let root = tempfile::tempdir().unwrap();
            let root = root.path();
            let w = worker(root);
            crate::cli::worker::tests_support::record_calls(&w);
            called(&w, "toolu_1", SHARED, "0000-demo").await;
            called(&w, "toolu_2", tool, "0000-demo").await;
            asked(&w, "cc_p_1", SHARED, "0000-demo", Some(Decision::AllowOnce));
            std::fs::write(root.join("held"), titled("0000-demo")).unwrap();
            attached(&w).await;
            assert!(ticked(&w, root).await, "a card asks: {tool}");
            assert!(chose(root).is_empty(), "{tool}");
            w.stop();
        }
    }

    // Prevents: the second of two equal calls losing its answer when the
    // first, answered in its dialog, ends.
    #[tokio::test]
    async fn each_of_two_equal_calls_keeps_its_answer() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        crate::cli::worker::tests_support::record_calls(&w);
        called(&w, "toolu_1", SHARED, "0000-demo").await;
        called(&w, "toolu_2", SHARED, "0000-demo").await;
        asked(&w, "cc_p_1", SHARED, "0000-demo", Some(Decision::AllowOnce));
        asked(&w, "cc_p_2", SHARED, "0000-demo", Some(Decision::AllowOnce));
        std::fs::write(root.join("held"), titled("0000-demo")).unwrap();
        attached(&w).await;
        assert!(!ticked(&w, root).await, "answered");
        assert_eq!(
            w.with("c1", |s| (s.asked.len(), s.given.len())),
            Some((1, 1))
        );
        call_over(&w, "toolu_1").await;
        assert_eq!(
            w.with("c1", |s| (s.asked.len(), s.given.len())),
            Some((1, 0))
        );
        call_over(&w, "toolu_2").await;
        assert_eq!(w.with("c1", |s| s.asked.len()), Some(0));
        w.stop();
    }

    // Prevents: an answer forgotten while a hint covers the footer of the
    // dialog it is for, which then sent the person to the terminal (PR #2554
    // review).
    #[tokio::test]
    async fn an_answer_is_kept_while_a_hint_covers_its_dialogs_footer() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), "Bash command").unwrap();
        attached(&w).await;
        drawn(&w, "Bash command").await;
        let pane = w.pane("c1").unwrap();
        pane.write(b"d").unwrap();
        drawn(&w, "ctrl+d again").await;
        assert!(pane::open_dialog(&pane.screen()).is_none());
        asked(&w, "cc_p_1", "Bash", "0000-demo", Some(Decision::AllowOnce));
        tokio::time::sleep(Duration::from_millis(TERM_AFTER_MS + 50)).await;
        w.terminal_tick().await;
        assert_eq!(w.with("c1", |s| s.asked.len()), Some(1));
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
        w.relay_permission(
            "c1",
            "cc_p_2",
            TOOL,
            "Read all comments",
            choice,
            w.raised_dialog("c1", TOOL, &json!({})),
        )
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
            w.raised_dialog("c1", TOOL, &json!({})),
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
            w.raised_dialog("c1", TOOL, &json!({})),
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
            w.raised_dialog("c1", TOOL, &json!({})),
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
                w.raised_dialog("c1", TOOL, &json!({})),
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
        // What the worker gave, not "closed in the terminal" (PR #2225
        // review).
        assert_eq!(relays(&w)[3].3, json!("allowed"));
        assert_eq!(w.with("c1", |s| s.failed_relays.len()), Some(0));
        let missing = w.retry_relay("c1", "cc_p_6").await.unwrap_err();
        assert!(missing.to_string().contains("not_found"), "{missing}");
        w.stop();
    }

    // Prevents: Try again giving a failed answer to another dialog of the
    // same tool that took its dialog's place (the next call, which waits
    // for an answer of its own) (PR #2225 review).
    #[tokio::test]
    async fn try_again_answers_only_the_dialog_the_answer_was_for() {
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
        drawn(&w, "Read All Comments").await;
        let outcome = w
            .relay_permission(
                "c1",
                "cc_p_7",
                TOOL,
                "Read all comments",
                Decision::AllowOnce,
                w.raised_dialog("c1", TOOL, &json!({})),
            )
            .await;
        assert!(matches!(outcome, Relayed::Failed(_)), "{outcome:?}");
        // The next call of the same tool asks, in its place.
        std::fs::write(
            root.join("held"),
            "Claude Artifacts — Read All Comments Tool: (MCP) doc_id: d2",
        )
        .unwrap();
        std::fs::remove_file(root.join("stuck")).unwrap();
        w.pane("c1").unwrap().write(b"x").unwrap();
        drawn(&w, "doc_id: d2").await;
        let answer = w.retry_relay("c1", "cc_p_7").await.unwrap();
        assert_eq!(answer, json!({ "state": "applied" }));
        assert!(chose(root).is_empty(), "{:?}", calls(root));
        assert_eq!(relays(&w).last().unwrap().3, json!(CLOSED_IN_TERMINAL));
        assert!(
            pane::permission_dialog(&w.pane("c1").unwrap().screen()).is_some(),
            "the new dialog still waits"
        );
        w.stop();
    }

    // Prevents: a failed relay's record dropped before the harness took
    // how its dialog went: the card kept offering Try again, which then
    // answered not_found (PR #2225 review).
    #[tokio::test]
    async fn a_relay_outcome_stays_until_the_harness_takes_it() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        attached(&w).await;
        crate::cli::worker::tests_support::reply(
            &w,
            "harness::ask::relay",
            |_| json!({ "__error": "timeout" }),
        );
        w.with("c1", |s| {
            s.failed_relays.push(crate::cli::sess::FailedRelay {
                question: "cc_p_r".into(),
                tool: TOOL.into(),
                label: "Read all comments".into(),
                decision: Decision::AllowOnce,
                at_ms: now_ms(),
                dialog: None,
                closed: None,
                reports: 0,
                next_report_ms: 0,
            })
        });
        w.terminal_tick().await;
        reports_sent(&w).await;
        let kept = w.with("c1", |s| s.failed_relays.clone()).unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].closed.as_deref(), Some(CLOSED_IN_TERMINAL));
        // Try again reports it again, and gives nothing in the terminal.
        assert_eq!(
            w.retry_relay("c1", "cc_p_r").await.unwrap(),
            json!({ "state": "failed" })
        );
        assert_eq!(w.with("c1", |s| s.failed_relays.len()), Some(1));
        crate::cli::worker::tests_support::reply(&w, "harness::ask::relay", |_| json!({}));
        // The tick reports it again once it is due.
        w.with("c1", |s| s.failed_relays[0].next_report_ms = 0);
        w.terminal_tick().await;
        reports_sent(&w).await;
        assert_eq!(w.with("c1", |s| s.failed_relays.len()), Some(0));
        let states: Vec<(String, Value)> = relays(&w).into_iter().map(|r| (r.0, r.3)).collect();
        assert_eq!(states.len(), 3, "{states:?}");
        assert!(
            states
                .iter()
                .all(|(state, detail)| state == "applied" && *detail == json!(CLOSED_IN_TERMINAL))
        );
        assert!(chose(root).is_empty());
        w.stop();
    }

    // Prevents: "The rule … is kept for this conversation" when the worker
    // could not record it (the terminal's Yes allows this call only, and
    // the next one asks again) (PR #2225 review).
    #[tokio::test]
    async fn an_always_not_recorded_is_not_said_kept() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(
            root.join("held"),
            "Claude Artifacts — Read All Comments Tool: (MCP)",
        )
        .unwrap();
        attached(&w).await;
        let always = Decision::Always {
            scope: "session".into(),
            label: crate::cli::permission::ALWAYS_SESSION.into(),
            updates: vec![
                json!({ "type": "addRules", "rules": [{ "toolName": TOOL }], "behavior": "allow", "destination": "session" }),
            ],
            text: TOOL.into(),
            plain: "Read all comments".into(),
        };
        let outcome = w
            .relay_permission(
                "c1",
                "cc_p_8",
                TOOL,
                "Read all comments",
                always,
                w.raised_dialog("c1", TOOL, &json!({})),
            )
            .await;
        assert_eq!(outcome, Relayed::Applied("allowed".into()));
        let notices = crate::cli::worker::tests_support::notices(&w);
        assert!(
            notices
                .iter()
                .any(|n| n.contains("could not be kept for this conversation")),
            "{notices:?}"
        );
        w.stop();
    }

    /// The recorded PermissionRequest for `TOOL` from Claude session `u1`,
    /// with a rule suggested for it.
    fn tool_event(cwd: &str, request_id: &str) -> Value {
        json!({
            "hook_event_name": "PermissionRequest", "session_id": "u1", "cwd": cwd,
            "tool_name": TOOL, "tool_input": {},
            "permission_suggestions": [{ "type": "addRules", "rules": [{ "toolName": TOOL }], "behavior": "allow", "destination": "localSettings" }],
            crate::cli::hooks::REQUEST_ID: request_id,
        })
    }

    async fn until(what: &str, mut done: impl FnMut() -> bool) {
        let end = now_ms() + 5_000;
        while !done() {
            assert!(now_ms() < end, "{what}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    // Prevents: "Saved in .claude/settings.local.json" untrue when Claude
    // Code takes the answer only in its terminal (its Yes allows once): a
    // project Always given there is written into the file by the worker, and
    // a conversation Always is kept in the ledger, so neither asks again.
    #[tokio::test]
    async fn an_always_given_in_the_terminal_is_kept() {
        for (label, scope) in [
            (crate::cli::permission::ALWAYS_PROJECT, "project"),
            (crate::cli::permission::ALWAYS_SESSION, "session"),
        ] {
            let root = tempfile::tempdir().unwrap();
            let root = root.path();
            let w = worker(root);
            let cwd = root.join("acme-web");
            std::fs::create_dir_all(&cwd).unwrap();
            let cwd = cwd.to_string_lossy().into_owned();
            w.with("c1", |s| {
                s.cwd = cwd.clone();
                s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms()));
            });
            w.mark_resumed();
            std::fs::write(
                root.join("held"),
                "Claude Artifacts — Read All Comments Tool: (MCP)",
            )
            .unwrap();
            attached(&w).await;
            let hook = {
                let (w, event) = (w.clone(), tool_event(&cwd, "r1"));
                tokio::spawn(
                    async move { w.on_hook(event, crate::cli::hooks::Abort::default()).await },
                )
            };
            until("the card waits", || {
                w.with("c1", |s| !s.asks.is_empty()) == Some(true)
            })
            .await;
            w.on_answer(json!({
                "session_id": "c1", "question_id": "cc_p_r1",
                "answers": [{ "header": "Permission", "choice": label }], "dismissed": false,
            }))
            .await;
            let out = hook.await.unwrap().unwrap();
            assert_eq!(out["hookSpecificOutput"]["decision"]["behavior"], "allow");
            until("given in the terminal", || chose(root) == ["chose Yes"]).await;
            until("applied", || relays(&w).iter().any(|r| r.0 == "applied")).await;
            let notices = crate::cli::worker::tests_support::notices(&w);
            let local = Path::new(&cwd).join(".claude/settings.local.json");
            if scope == "project" {
                let v: Value = serde_json::from_slice(&std::fs::read(&local).unwrap()).unwrap();
                assert_eq!(v["permissions"]["allow"], json!([TOOL]));
                assert!(
                    notices
                        .iter()
                        .any(|n| n.contains("is saved in .claude/settings.local.json")),
                    "{notices:?}"
                );
            } else {
                assert!(!local.exists());
                let ledger = crate::cli::rules::load(&crate::cli::rules::session_file(
                    &w.config.state_dir,
                    "c1",
                ));
                assert_eq!(ledger.rules.len(), 1, "{ledger:?}");
                assert_eq!(ledger.rules[0].tool, TOOL);
                assert!(
                    notices
                        .iter()
                        .any(|n| n.contains("is kept for this conversation")),
                    "{notices:?}"
                );
                // The next request is allowed at once, with the rule.
                let again = w
                    .rearm_rule(
                        "c1",
                        tool_event(&cwd, "r2")["permission_suggestions"]
                            .as_array()
                            .unwrap(),
                        TOOL,
                        None,
                    )
                    .unwrap();
                assert_eq!(again.1[0]["destination"], "session");
            }
            w.stop();
        }
    }

    // Prevents: an answer from the Chat that says what it decided and
    // presses another call's dialog, and one that says it was delivered once
    // the person had answered in the terminal.
    #[tokio::test]
    async fn an_answer_says_what_it_decided_and_presses_its_own_dialog() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        let cwd = root.to_string_lossy().into_owned();
        w.with("c1", |s| {
            s.cwd = cwd.clone();
            s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms()));
        });
        w.mark_resumed();
        std::fs::write(root.join("held"), titled("0000-demo")).unwrap();
        attached(&w).await;
        let ask = |request_id: &str, slug: &str| {
            let (w, mut event) = (w.clone(), tool_event(&cwd, request_id));
            event["tool_name"] = json!(SHARED);
            event["tool_input"] = json!({ "slug": slug });
            tokio::spawn(async move { w.on_hook(event, crate::cli::hooks::Abort::default()).await })
        };
        let answer = |request_id: &str, choice: &str| {
            w.on_answer(json!({
                "session_id": "c1", "question_id": format!("cc_p_{request_id}"),
                "answers": [{ "header": "Permission", "choice": choice }], "dismissed": false,
            }))
        };
        let waiting = |n: usize| w.with("c1", |s| s.asks.len()) == Some(n);

        // Two calls asked for at once; the terminal shows the second's dialog.
        let other = ask("r1", "1111-other");
        until("the first card waits", || waiting(1)).await;
        // Its card ended the turn that asked: Claude Code goes on in the next.
        until("the asking turn ended", || ended(&w, "t1")).await;
        w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new("t2", now_ms()));
        });
        let own = ask("r2", "0000-demo");
        until("both cards wait", || waiting(2)).await;
        assert_eq!(
            answer("r1", DENY).await,
            json!({ "delivered": true, "decision": "deny" })
        );
        other.await.unwrap().unwrap();
        tokio::time::sleep(Duration::from_millis(2 * TAKEN_MS)).await;
        assert_eq!(chose(root), Vec::<String>::new());
        assert_eq!(
            answer("r2", ALLOW_ONCE).await,
            json!({ "delivered": true, "decision": "allow" })
        );
        own.await.unwrap().unwrap();
        until("given in the terminal", || chose(root) == ["chose Yes"]).await;
        // The fake takes its dialog away after it says what was chosen: the
        // next one, written before that, would go with it.
        until("its dialog went", || !root.join("held").exists()).await;
        w.stop();

        // Answered in the terminal: an answer from the Chat after it is not
        // delivered, and decides nothing.
        std::fs::write(root.join("held"), titled("2222-notes")).unwrap();
        let w = worker(root);
        w.with("c1", |s| {
            s.cwd = cwd.clone();
            s.turn = Some(crate::cli::sess::Turn::new("t3", now_ms()));
        });
        w.mark_resumed();
        attached(&w).await;
        let mut event = tool_event(&cwd, "r3");
        event["tool_name"] = json!(SHARED);
        event["tool_input"] = json!({ "slug": "2222-notes" });
        let hook = {
            let w = w.clone();
            tokio::spawn(async move { w.on_hook(event, crate::cli::hooks::Abort::default()).await })
        };
        until("the card waits", || {
            w.with("c1", |s| s.asks.len()) == Some(1)
        })
        .await;
        // The watch takes a dialog for answered only after it saw it open: it
        // is drawn, and the watch began, once the turn that asked has ended.
        drawn(&w, "esc to cancel").await;
        until("the asking turn ended", || ended(&w, "t3")).await;
        tokio::time::sleep(Duration::from_millis(4 * WATCH_MS)).await;
        w.pane("c1").unwrap().write(b"\r").unwrap();
        let answered = tokio::time::timeout(Duration::from_secs(5), hook)
            .await
            .expect("the hook goes on");
        assert_eq!(answered.unwrap(), None);
        until("the card withdrawn", || {
            withdrawn(&w) == [("cc_p_r3".to_string(), WITHDRAW_IN_TERMINAL.to_string())]
        })
        .await;
        let late = w
            .on_answer(json!({
                "session_id": "c1", "question_id": "cc_p_r3",
                "answers": [{ "header": "Permission", "choice": DENY }], "dismissed": false,
            }))
            .await;
        assert_eq!(late, json!({ "delivered": false }));
        assert_eq!(chose(root), ["chose Yes", "chose Yes"]);
        w.stop();
    }

    // Prevents: a Write over an existing file (Claude Code's "Overwrite
    // file" dialog) never matched to its card, so neither an answer in the
    // terminal nor one Claude Code did not take from its hook was seen.
    #[tokio::test]
    async fn the_overwrite_dialog_is_a_writes_own() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), "Overwrite file src/billing.ts").unwrap();
        attached(&w).await;
        let dialog = pane::permission_dialog(&w.pane("c1").unwrap().screen()).unwrap();
        assert!(pane::dialog_names_tool(&dialog, "Write"), "{dialog}");
        let watch = {
            let w = w.clone();
            tokio::spawn(async move { w.answered_in_terminal("c1", "Write", &json!({})).await })
        };
        tokio::time::sleep(Duration::from_millis(400)).await;
        w.pane("c1").unwrap().write(b"\x1b[B").unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        w.pane("c1").unwrap().write(b"\r").unwrap();
        let seen = tokio::time::timeout(Duration::from_secs(5), watch)
            .await
            .expect("seen")
            .unwrap();
        assert_eq!(seen, Some("denied"));
        w.stop();
        // An Allow Claude Code did not take is given there.
        let w = worker(root);
        std::fs::write(root.join("held"), "Overwrite file src/billing.ts").unwrap();
        attached(&w).await;
        let outcome = w
            .relay_permission(
                "c1",
                "cc_p_7",
                "Write",
                "Overwrite src/billing.ts",
                Decision::AllowOnce,
                w.raised_dialog("c1", "Write", &json!({})),
            )
            .await;
        assert_eq!(outcome, Relayed::Applied("allowed".into()));
        assert_eq!(chose(root), ["chose No", "chose Yes"]);
        w.stop();
    }

    // Prevents: the Chat's answer for one dialog given to another drawn
    // while the relay waited for the session (another command, another
    // file), and the same dialog with its selection moved read as another.
    #[tokio::test]
    async fn a_relay_answers_only_the_same_dialog_whole() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let held_text = "Claude Artifacts — Read All Comments Tool: (MCP)";
        let w = worker(root);
        std::fs::write(root.join("held"), held_text).unwrap();
        attached(&w).await;
        // The selection moves while the relay looks: still the same dialog.
        let relay = {
            let w = w.clone();
            tokio::spawn(async move {
                w.relay_permission(
                    "c1",
                    "cc_p_8",
                    TOOL,
                    "Read all comments",
                    Decision::AllowOnce,
                    w.raised_dialog("c1", TOOL, &json!({})),
                )
                .await
            })
        };
        tokio::time::sleep(Duration::from_millis(250)).await;
        w.pane("c1").unwrap().write(b"\x1b[B").unwrap();
        assert_eq!(relay.await.unwrap(), Relayed::Applied("allowed".into()));
        assert_eq!(chose(root), ["chose Yes"]);
        w.stop();

        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), held_text).unwrap();
        attached(&w).await;
        let launching = w.with("c1", |s| s.launching.clone()).unwrap();
        let held = launching.clone().try_lock_owned().unwrap();
        let relay = {
            let w = w.clone();
            tokio::spawn(async move {
                w.relay_permission(
                    "c1",
                    "cc_p_9",
                    TOOL,
                    "Read all comments",
                    Decision::AllowOnce,
                    w.raised_dialog("c1", TOOL, &json!({})),
                )
                .await
            })
        };
        // Past the look, waiting for the lock: another dialog with the same
        // header and other options is drawn (an answer by header alone
        // would go to it).
        tokio::time::sleep(Duration::from_millis(TAKEN_MS + 300)).await;
        std::fs::write(root.join("three"), "").unwrap();
        w.pane("c1").unwrap().write(b"x").unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        drop(held);
        let outcome = relay.await.unwrap();
        assert_eq!(outcome, Relayed::Applied(CLOSED_IN_TERMINAL.into()));
        assert!(chose(root).is_empty(), "{:?}", calls(root));
        w.stop();
    }

    // Prevents: a relay that failed reported "answered in the terminal"
    // (or "allowed") once its dialog went with a Stop, and a dialog gone
    // with no outcome on the screen reported "allowed".
    #[tokio::test]
    async fn a_failed_relay_whose_dialog_went_says_how() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        attached(&w).await;
        let failed = |q: &str, at_ms: u64| crate::cli::sess::FailedRelay {
            question: q.into(),
            tool: TOOL.into(),
            label: "Read all comments".into(),
            decision: Decision::AllowOnce,
            at_ms,
            dialog: None,
            closed: None,
            reports: 0,
            next_report_ms: 0,
        };
        let now = now_ms();
        w.with("c1", |s| {
            s.failed_relays.push(failed("cc_p_a", now - 1_000));
            s.stopped_ms = now;
        });
        w.terminal_tick().await;
        reports_sent(&w).await;
        // Withdrawn `turn_stopped`, not reported applied.
        let withdrawn: Vec<Value> = crate::cli::worker::tests_support::calls(&w)
            .into_iter()
            .filter(|(f, _)| f == "harness::ask::withdraw")
            .map(|(_, p)| p)
            .collect();
        assert_eq!(withdrawn.len(), 1, "{withdrawn:?}");
        assert_eq!(withdrawn[0]["question_id"], "cc_p_a");
        assert_eq!(withdrawn[0]["reason"], WITHDRAW_TURN_STOPPED);
        assert!(relays(&w).is_empty(), "{:?}", relays(&w));
        // A harness that refuses to withdraw an answered card: the relay
        // ends with the detail, never "allowed".
        crate::cli::worker::tests_support::reply(
            &w,
            "harness::ask::withdraw",
            |_| json!({ "__error": "already answered" }),
        );
        w.with("c1", |s| s.failed_relays.push(failed("cc_p_s", now - 500)));
        w.terminal_tick().await;
        reports_sent(&w).await;
        let states = relays(&w);
        assert_eq!(states.len(), 1, "{states:?}");
        assert_eq!(states[0].0, "applied");
        assert_eq!(states[0].3, json!(WITHDRAW_TURN_STOPPED));
        // No Stop since it failed: closed in the terminal, never "allowed".
        w.with("c1", |s| s.failed_relays.push(failed("cc_p_b", now_ms())));
        w.terminal_tick().await;
        reports_sent(&w).await;
        assert_eq!(relays(&w)[1].3, json!(CLOSED_IN_TERMINAL));
        // Try again with the dialog gone says the same.
        w.with("c1", |s| s.failed_relays.push(failed("cc_p_c", now_ms())));
        assert_eq!(
            w.retry_relay("c1", "cc_p_c").await.unwrap(),
            json!({ "state": "applied" })
        );
        assert_eq!(relays(&w).last().unwrap().3, json!(CLOSED_IN_TERMINAL));
        w.stop();
    }

    // Prevents: a terminal card's Stop pressing Escape on a dialog drawn
    // after the card opened (it would cancel what the person never saw).
    #[tokio::test]
    async fn stop_presses_escape_only_for_the_cards_own_dialog() {
        for same in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let root = root.path();
            let w = worker(root);
            std::fs::write(root.join("held"), "Bash command").unwrap();
            attached(&w).await;
            // A launch that still owes the Chat's message (`same`): Stop
            // ends its turn, and nothing is typed.
            w.with("c1", |s| {
                let mut turn = crate::cli::sess::Turn::new("t1", now_ms());
                turn.untyped = same;
                s.turn = Some(turn);
                s.ready_wait = same;
            });
            drawn(&w, "Bash command").await;
            let shown = pane::open_dialog(&w.pane("c1").unwrap().screen()).unwrap();
            let dialog = if same {
                shown
            } else {
                "Edit file\nsrc/other.ts\nDo you want to make this edit?".to_string()
            };
            let request = terminal_card("dialog", None, &dialog);
            // As the tick does: the card is held for its dialog.
            w.with("c1", |s| {
                s.term_card = Some(("cc_term_t".into(), dialog.clone()))
            });
            let card = {
                let w = w.clone();
                tokio::spawn(async move {
                    w.run_terminal_card("c1", "cc_term_t", request, &dialog)
                        .await
                })
            };
            until("the card waits", || {
                w.with("c1", |s| !s.asks.is_empty()) == Some(true)
            })
            .await;
            w.on_answer(json!({
                "session_id": "c1", "question_id": "cc_term_t",
                "answers": [{ "header": "Terminal", "choice": TERM_STOP }], "dismissed": false,
            }))
            .await;
            card.await.unwrap();
            tokio::time::sleep(Duration::from_millis(600)).await;
            let escaped = calls(root).iter().any(|c| c == "escape");
            let notices = crate::cli::worker::tests_support::notices(&w);
            if same {
                assert!(escaped, "{:?}", calls(root));
                // Its turn ended as the card opened: the Chat says that its
                // message goes nowhere.
                assert_eq!(notices, [crate::cli::behind::STOPPED]);
                assert_eq!(w.with("c1", |s| s.behind.len()), Some(0));
                assert!(ended(&w, "t1"));
            } else {
                assert!(!escaped, "{:?}", calls(root));
                assert!(
                    notices.iter().any(|n| n.contains("Stop pressed nothing")),
                    "{notices:?}"
                );
            }
            w.stop();
        }
    }

    // Prevents: a hook card withdrawn as gone because its hook arrived
    // while the terminal card's list call was out (the card would close
    // under the person's eyes, its hook still waiting).
    #[tokio::test]
    async fn no_card_is_withdrawn_for_a_hook_that_arrived_meanwhile() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), "Bash command").unwrap();
        attached(&w).await;
        w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms()))
        });
        let weak = Arc::downgrade(&w);
        crate::cli::worker::tests_support::reply(&w, "harness::ask::list", move |_| {
            if let Some(w) = weak.upgrade() {
                w.with("c1", |s| s.hooks_in_flight += 1);
            }
            json!({ "entries": [{ "question_id": "cc_p_old", "state": "open" }] })
        });
        w.terminal_tick().await;
        tokio::time::sleep(Duration::from_millis(TERM_AFTER_MS + 100)).await;
        w.terminal_tick().await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        let functions: Vec<String> = crate::cli::worker::tests_support::calls(&w)
            .into_iter()
            .map(|(f, _)| f)
            .collect();
        assert!(
            functions.iter().any(|f| f == "harness::ask::list"),
            "{functions:?}"
        );
        assert!(
            !functions.iter().any(|f| f == "harness::ask::withdraw"),
            "{functions:?}"
        );
        assert!(
            !functions.iter().any(|f| f == "harness::ask::open"),
            "{functions:?}"
        );
        assert_eq!(w.with("c1", |s| s.term_card.clone()), Some(None));
        w.stop();
    }

    // Prevents: a card left open (and the hook waiting for good) after the
    // person answered Claude Code's dialog in the terminal, which Claude
    // Code takes without the hook (2.1.346).
    #[tokio::test]
    async fn an_answer_in_the_terminal_is_seen() {
        // A Yes leaves nothing on the screen that says the call ran: never
        // "allowed" (D113).
        for (key, expected) in [("", CLOSED_IN_TERMINAL), ("\x1b[B", "denied")] {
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
                tokio::spawn(async move { w.answered_in_terminal("c1", TOOL, &json!({})).await })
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
        by_hand(&w);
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
        // Answered in the terminal: the card is withdrawn, on the second
        // look that finds no dialog.
        let until = now_ms() + 3_000;
        while w.with("c1", |s| s.asks.is_empty()) == Some(true) && now_ms() < until {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        w.pane("c1").unwrap().write(b"\r").unwrap();
        drawn(&w, "? for shortcuts").await;
        w.terminal_tick().await;
        assert!(withdrawn(&w).is_empty(), "{:?}", withdrawn(&w));
        w.terminal_tick().await;
        assert_eq!(
            withdrawn(&w),
            vec![(question.clone(), "answered_in_terminal".to_string())]
        );
        assert_eq!(w.with("c1", |s| s.term_card.clone()), Some(None));
        w.stop();
    }

    /// The cards `w` withdrew: (question, reason).
    fn withdrawn(w: &Worker) -> Vec<(String, String)> {
        crate::cli::worker::tests_support::calls(w)
            .into_iter()
            .filter(|(f, _)| f == "harness::ask::withdraw")
            .map(|(_, p)| {
                (
                    p["question_id"].as_str().unwrap_or_default().to_string(),
                    p["reason"].as_str().unwrap_or_default().to_string(),
                )
            })
            .collect()
    }

    /// The notices of the turns `w` opened for Claude Code going on by
    /// itself (`harness::send`).
    fn wakes(w: &Worker) -> Vec<String> {
        crate::cli::worker::tests_support::calls(w)
            .into_iter()
            .filter(|(f, _)| f == "harness::send")
            .map(|(_, p)| {
                p["message"]["content"][0]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string()
            })
            .collect()
    }

    /// Whether the turn `turn` of `w` ended (reported to the harness).
    fn ended(w: &Worker, turn: &str) -> bool {
        crate::cli::worker::tests_support::turn_reports(w)
            .iter()
            .any(|(t, status)| t == turn && status == "completed")
    }

    /// Blinks the `●` drawn above the fake's dialog, once drawn.
    async fn blink(w: &Arc<Worker>) {
        let pane = w.pane("c1").unwrap();
        let lit = |p: &Pane| p.screen().starts_with('●');
        let before = lit(&pane);
        pane.write(b"b").unwrap();
        until("the blink drawn", || lit(&pane) != before).await;
    }

    /// Ticks until the terminal card of `w` opened; its question.
    async fn terminal_card_opened(w: &Arc<Worker>) -> String {
        card_opened(w, false).await
    }

    /// [`terminal_card_opened`], the `●` above the dialog blinking between
    /// any two looks when `blinking`.
    async fn card_opened(w: &Arc<Worker>, blinking: bool) -> String {
        let end = now_ms() + 10_000;
        let question = loop {
            w.terminal_tick().await;
            if let Some((q, _)) = w.with("c1", |s| s.term_card.clone()).flatten() {
                break q;
            }
            assert!(now_ms() < end, "no terminal card");
            if blinking {
                blink(w).await;
            }
            tokio::time::sleep(Duration::from_millis(if blinking { 100 } else { 200 })).await;
        };
        until("the card waits", || {
            w.with("c1", |s| !s.asks.is_empty()) == Some(true)
        })
        .await;
        question
    }

    /// The dialog shown is one the Chat could not choose an option of.
    fn by_hand(w: &Worker) {
        let shown = pane::open_dialog(&w.pane("c1").unwrap().screen()).unwrap();
        w.with("c1", |s| {
            s.term_by_hand = Some(pane::dialog_identity(&shown))
        });
    }

    /// The request the last card of `w` opened with.
    fn last_card(w: &Worker) -> Value {
        crate::cli::worker::tests_support::calls(w)
            .into_iter()
            .rev()
            .find(|(f, _)| f == "harness::ask::open")
            .map(|(_, p)| p["request"].clone())
            .expect("a card opened")
    }

    // Prevents: a dialog the Chat could answer sending the person to Claude
    // Code's terminal, and one that left no record (devserver, 2026-12-23).
    #[tokio::test]
    async fn a_dialog_with_options_is_answered_from_the_chat() {
        for (three, choice, chosen) in [
            (false, "No", "chose No"),
            (
                true,
                "Yes, and don't ask again for demo commands",
                "chose Yes, and don't ask again for demo commands",
            ),
        ] {
            let root = tempfile::tempdir().unwrap();
            let root = root.path();
            let w = worker(root);
            std::fs::write(root.join("held"), "Bash command").unwrap();
            if three {
                std::fs::write(root.join("three"), "").unwrap();
            }
            attached(&w).await;
            w.with("c1", |s| {
                s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms()))
            });
            drawn(&w, "Bash command").await;
            let question = terminal_card_opened(&w).await;
            assert!(question.starts_with(TERM_CHOICE_PREFIX), "{question}");
            until("the asking turn ended", || ended(&w, "t1")).await;
            let request = last_card(&w);
            assert!(request["terminal"].is_null(), "{request}");
            let asks = &request["questions"][0];
            assert_eq!(asks["question"], "Bash command\nDo you want to proceed?");
            assert_eq!(asks["options"][0]["label"], "Yes");
            w.on_answer(json!({
                "session_id": "c1", "question_id": question,
                "answers": [{ "header": "Claude Code", "choice": choice }], "dismissed": false,
            }))
            .await;
            until("the option chosen", || chose(root) == [chosen]).await;
            until("no answer on its way", || {
                w.with("c1", |s| s.hooks_in_flight) == Some(0)
            })
            .await;
            let needs = w.needs_list(&Default::default());
            assert_eq!(needs["total"], 1, "{needs}");
            assert_eq!(needs["needs"][0]["answer_in"], "chat");
            assert_eq!(needs["needs"][0]["outcome"], "chosen_in_chat");
            assert_eq!(needs["needs"][0]["choice"], choice);
            w.stop();
        }
    }

    fn typed(root: &Path) -> Vec<String> {
        calls(root)
            .iter()
            .filter_map(|c| c.strip_prefix("typed "))
            .map(str::to_string)
            .collect()
    }

    /// The harness hands `turn` over with the person's `words`, as it does
    /// for whatever the apps send: an answer to a question card too.
    async fn sent(w: &Arc<Worker>, turn: &str, words: &str) {
        let taken = w
            .on_turn(json!({
                "session_id": "c1", "turn_id": turn, "user_entry_id": format!("e_{turn}"),
                "message": { "role": "user", "content": [{ "type": "text", "text": words }] },
            }))
            .await;
        assert_eq!(taken["accepted"], true, "{taken}");
    }

    /// Ticks until `done`.
    async fn ticks(w: &Arc<Worker>, what: &str, mut done: impl FnMut() -> bool) {
        let end = now_ms() + 8_000;
        while !done() {
            assert!(now_ms() < end, "{what}");
            w.terminal_tick().await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// A worker whose message in `t1` met "Resume from summary?" as Claude
    /// Code started, and the card about it. The harness answers a card the
    /// way it does: it hands the answer over.
    async fn held_at_launch(root: &Path, delegated: bool) -> (Arc<Worker>, String) {
        let w = worker(root);
        {
            let me = Arc::downgrade(&w);
            crate::cli::worker::tests_support::reply(&w, "harness::ask::answer", move |p| {
                let (w, p) = (me.upgrade().unwrap(), p.clone());
                tokio::spawn(async move { w.on_answer(p).await });
                json!({ "outcome": "delivered" })
            });
        }
        // And starts the turn a notice asks for.
        {
            let me = Arc::downgrade(&w);
            crate::cli::worker::tests_support::reply(&w, "harness::send", move |p| {
                let (w, key) = (me.upgrade().unwrap(), p["idempotency_key"].clone());
                tokio::spawn(async move {
                    let entry = crate::cli::turns::marker_entry_id(key.as_str().unwrap());
                    w.on_turn(json!({
                        "session_id": "c1", "turn_id": "t_wake", "user_entry_id": entry,
                        "message": { "role": "user", "content": "" },
                    }))
                    .await
                });
                json!({ "queued": true })
            });
        }
        std::fs::write(root.join("held"), "Resume from summary?").unwrap();
        attached(&w).await;
        w.with("c1", |s| {
            s.bg = Some("ab12cd34".into());
            s.delegated = delegated;
            let mut turn = crate::cli::sess::Turn::new("t1", now_ms());
            turn.untyped = true;
            turn.entry = Some("e_t1".into());
            s.turn = Some(turn);
            s.unsent = Some(json!({ "role": "user", "content": "say BANANA" }));
        });
        drawn(&w, "Resume from summary?").await;
        let launch = {
            let (w, pane) = (w.clone(), w.pane("c1").unwrap());
            tokio::spawn(async move {
                // As a launch does: held until the prompt shows.
                let lock = w.with("c1", |s| s.launching.clone()).unwrap();
                let _launching = lock.lock_owned().await;
                w.wait_ready("c1", &pane, Default::default(), Some("t1"))
                    .await
            })
        };
        until("the launch waits", || {
            w.with("c1", |s| s.ready_wait) == Some(true)
        })
        .await;
        let question = terminal_card_opened(&w).await;
        let gave_up = tokio::time::timeout(Duration::from_secs(3), launch)
            .await
            .expect("the launch lets go")
            .unwrap();
        assert!(gave_up.is_err(), "the launch types nothing");
        (w, question)
    }

    // Prevents: a message behind a dialog's card (an old session's resume)
    // lost after 45 s, and the card with no way to answer it from the apps:
    // they send the pick as a message, which a turn that still ran refused
    // (PR #2556 review).
    #[tokio::test]
    async fn a_message_behind_a_card_is_typed_once_the_app_answers_it() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let (w, _) = held_at_launch(root, false).await;
        until("the asking turn ended", || ended(&w, "t1")).await;
        sent(&w, "t2", "Claude Code: Yes").await;
        ticks(&w, "the message typed", || !typed(root).is_empty()).await;
        assert_eq!(chose(root), ["chose Yes"]);
        assert_eq!(typed(root), ["say BANANA"]);
        until("noted as typed", || {
            w.with("c1", |s| s.typed_entry.clone()).flatten().as_deref() == Some("e_t1")
        })
        .await;
        // In the answer's turn, as the message of any turn.
        assert!(!ended(&w, "t2"));
        w.with("c1", |s| {
            let turn = s.turn.as_ref().unwrap();
            assert_eq!(turn.id, "t2");
            assert!(!turn.untyped && !turn.prompt_seen);
            assert!(s.steers.is_empty() && s.unsent.is_none());
        });
        w.stop();
    }

    // Prevents: a message typed while Claude Code goes on with the work its
    // question interrupted: that work's end closed the message's turn (PR
    // #2556 review). A later retry must not type an older message either.
    #[tokio::test]
    async fn a_message_behind_a_card_goes_into_the_work_that_goes_on() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let (w, _) = held_at_launch(root, false).await;
        std::fs::write(root.join("busy"), "").unwrap();
        until("the asking turn ended", || ended(&w, "t1")).await;
        w.with("c1", |s| s.unsent = Some(json!("stopped long ago")));
        sent(&w, "t2", "Claude Code: Yes").await;
        ticks(&w, "the message typed", || !typed(root).is_empty()).await;
        assert_eq!(typed(root), ["say BANANA"]);
        w.with("c1", |s| {
            assert_eq!(s.turn_id().as_deref(), Some("t2"));
            assert_eq!(s.steers.len(), 1);
            assert_eq!(s.steers[0].entry_id, "e_t1");
            assert_eq!(s.unsent, None);
        });
        use crate::cli::steer::{Idle, idle};
        assert_eq!(w.with("c1", idle), Some(Idle::Hold));
        assert_eq!(w.on_steered_prompt("c1", "say BANANA").await, None);
        assert_eq!(w.with("c1", idle), Some(Idle::End));
        w.stop();
    }

    // Prevents: a card the apps show as closed once a message went past it,
    // with Claude Code still waiting (PR #2556 review): it opens again in
    // the message's turn. And messages typed out of order.
    #[tokio::test]
    async fn a_card_opens_again_below_a_message_sent_beside_it() {
        for by_hand in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let root = root.path();
            let (w, first) = held_at_launch(root, false).await;
            until("the asking turn ended", || ended(&w, "t1")).await;
            if by_hand {
                self::by_hand(&w);
            }
            sent(&w, "t2", "and then APPLE").await;
            let second = terminal_card_opened(&w).await;
            assert_ne!(first, second);
            assert_eq!(second.starts_with(TERM_PREFIX), by_hand, "{second}");
            until("its turn ended too", || ended(&w, "t2")).await;
            let calls = crate::cli::worker::tests_support::calls(&w);
            let withdrawn: Vec<&Value> = calls
                .iter()
                .filter(|(f, _)| f == "harness::ask::withdraw")
                .map(|(_, p)| &p["question_id"])
                .collect();
            assert_eq!(withdrawn, [&json!(first)]);
            let opened = calls
                .iter()
                .rfind(|(f, _)| f == "harness::ask::open")
                .unwrap();
            assert_eq!(opened.1["turn_id"], "t2");
            // Any message goes behind a card for the terminal too.
            sent(&w, "t3", if by_hand { "Yes" } else { "Claude Code: Yes" }).await;
            if by_hand {
                let third = terminal_card_opened(&w).await;
                assert_ne!(second, third);
                w.pane("c1").unwrap().write(b"\r").unwrap();
                until("chosen by hand", || !chose(root).is_empty()).await;
                until("its turn ended as well", || ended(&w, "t3")).await;
            }
            let all = if by_hand { 3 } else { 2 };
            ticks(&w, "both typed", || {
                // Claude Code took the one just typed, and ran it.
                w.with("c1", |s| {
                    if let Some(t) = s.turn.as_mut().filter(|t| !t.untyped) {
                        t.prompt_seen = true;
                    }
                });
                typed(root).len() == all
            })
            .await;
            assert_eq!(typed(root)[..2], ["say BANANA", "and then APPLE"]);
            assert_eq!(chose(root), ["chose Yes"]);
            w.stop();
        }
    }

    // Prevents: a message typed after the person stopped what it waited for.
    #[tokio::test]
    async fn stop_drops_the_messages_behind_a_card() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let (w, question) = held_at_launch(root, false).await;
        until("the asking turn ended", || ended(&w, "t1")).await;
        w.with("c1", |s| {
            let mut turn = crate::cli::sess::Turn::new("t2", now_ms());
            turn.prompt_seen = true;
            s.turn = Some(turn);
        });
        w.on_cancel(json!({ "session_id": "c1", "turn_id": "t2" }))
            .await;
        assert_eq!(w.with("c1", |s| s.behind.len()), Some(0), "{question}");
        until("said in the Chat", || {
            crate::cli::worker::tests_support::notices(&w)
                .contains(&crate::cli::behind::STOPPED.to_string())
        })
        .await;
        w.stop();
    }

    // Prevents: an agent's sub-agent told finished while its message waits
    // for the person: its turn goes on, and the message is typed in it.
    #[tokio::test]
    async fn a_sub_agents_message_is_typed_in_its_own_turn() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let (w, question) = held_at_launch(root, true).await;
        assert!(!ended(&w, "t1"));
        w.on_answer(json!({
            "session_id": "c1", "question_id": question,
            "answers": [{ "header": "Claude Code", "choice": "Yes" }], "dismissed": false,
        }))
        .await;
        ticks(&w, "the message typed", || !typed(root).is_empty()).await;
        assert_eq!(typed(root), ["say BANANA"]);
        assert_eq!(
            w.with("c1", |s| s.turn_id()).flatten().as_deref(),
            Some("t1")
        );
        w.stop();
    }

    // Prevents: a command typed into the middle of Claude Code's work, or
    // held for good by what the conversation above the prompt says.
    #[tokio::test]
    async fn a_command_behind_a_card_waits_for_claude_code_to_be_idle() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let (w, _) = held_at_launch(root, false).await;
        std::fs::write(root.join("busy"), "").unwrap();
        until("the asking turn ended", || ended(&w, "t1")).await;
        w.with("c1", |s| {
            s.behind[0].message = json!({ "role": "user", "content": "/compact" })
        });
        sent(&w, "t2", "Claude Code: Yes").await;
        until("chosen", || !chose(root).is_empty()).await;
        for _ in 0..5 {
            w.terminal_tick().await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(w.with("c1", |s| s.behind.len()), Some(1));
        assert!(typed(root).is_empty());
        w.stop();
    }

    // Prevents: a message behind a command that waits for good once the
    // command ended its turn (PR #2556 review).
    #[tokio::test]
    async fn a_message_behind_a_command_is_typed_after_it() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let (w, _) = held_at_launch(root, false).await;
        until("the asking turn ended", || ended(&w, "t1")).await;
        w.with("c1", |s| {
            s.behind[0].message = json!({ "role": "user", "content": "/compact" })
        });
        sent(&w, "t2", "now do X").await;
        terminal_card_opened(&w).await;
        until("its turn ended", || ended(&w, "t2")).await;
        sent(&w, "t3", "Claude Code: Yes").await;
        ticks(&w, "the command typed", || typed(root) == ["/compact"]).await;
        until("noted as typed", || {
            w.with("c1", |s| s.turn.as_ref().is_some_and(|t| !t.untyped)) == Some(true)
        })
        .await;
        // Its output ends the turn, and a turn of its own types the rest.
        w.end_turn("c1", "completed", json!({}), false).await;
        ticks(&w, "the message typed", || typed(root).len() == 2).await;
        assert_eq!(typed(root), ["/compact", "now do X"]);
        w.stop();
    }

    // Prevents: a failure before a waiting message is typed handing the
    // harness the card's answer to type again, and a message kept again
    // after the ones sent later (PR #2556 review).
    #[tokio::test]
    async fn a_waiting_message_stays_the_first_and_is_not_its_turns_own() {
        let mut s = crate::cli::sess::Sess::new("c1", "/w");
        s.behind
            .push(serde_json::from_value(json!({ "message": "second", "entry": "e2" })).unwrap());
        let mut turn = crate::cli::sess::Turn::new("t2", now_ms());
        turn.untyped = true;
        turn.borrowed = true;
        turn.entry = Some("e1".into());
        s.turn = Some(turn.clone());
        s.unsent = Some(json!("first"));
        let report = crate::cli::turns::end_report("c1", &turn, "failed", json!({}));
        assert!(report.get("undelivered").is_none(), "{report}");
        assert!(crate::cli::behind::keep(&mut s, "t2"));
        let order: Vec<&Value> = s.behind.iter().map(|b| &b.message).collect();
        assert_eq!(order, [&json!("first"), &json!("second")]);
    }

    // Prevents: a message the person stopped, or that was dropped, typed by
    // the next worker (PR #2556 review).
    #[tokio::test]
    async fn a_stopped_message_is_not_typed_by_the_next_worker() {
        let root = tempfile::tempdir().unwrap();
        let (w, _) = held_at_launch(root.path(), false).await;
        until("the asking turn ended", || ended(&w, "t1")).await;
        w.with("c1", |s| {
            // Its turn took it, and has not typed it yet.
            let mut turn = crate::cli::sess::Turn::new("t2", now_ms());
            turn.untyped = true;
            turn.waited = Some(0);
            s.turn = Some(turn);
            s.unsent = Some(s.behind.remove(0).message);
        });
        let saved = |w: &Arc<Worker>| {
            let next = Worker::new(
                iii_sdk::IIIClient::new("ws://127.0.0.1:9"),
                w.config.clone(),
            );
            async move {
                next.load_state().await;
                next.with("c1", |s| s.behind.len())
            }
        };
        w.save_now().await.unwrap();
        assert_eq!(saved(&w).await, Some(1));
        w.end_turn("c1", "cancelled", json!({}), false).await;
        w.flush_state().await;
        assert_eq!(saved(&w).await, Some(0));
        w.stop();
    }

    // Prevents: a message behind a card lost as the worker restarts, or
    // kept for good once Claude Code is gone (PR #2556 review).
    #[tokio::test]
    async fn a_message_behind_a_card_outlives_the_worker() {
        for runs in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let root = root.path();
            let (w, _) = held_at_launch(root, false).await;
            until("the asking turn ended", || ended(&w, "t1")).await;
            w.save_now().await.unwrap();
            w.stop();
            // The next worker reads it.
            let again = Worker::new(
                iii_sdk::IIIClient::new("ws://127.0.0.1:9"),
                w.config.clone(),
            );
            again.load_state().await;
            crate::cli::worker::tests_support::record_calls(&again);
            crate::cli::worker::tests_support::reply(
                &again,
                "harness::status",
                |_| json!({ "status": "idle" }),
            );
            assert_eq!(again.with("c1", |s| s.behind.len()), Some(1));
            if !runs {
                again.with("c1", |s| s.bg = None);
            }
            again.resume_turns().await;
            again.with("c1", |s| s.started = true);
            if runs {
                // Its dialog gets a card again.
                ticks(&again, "attached", || again.pane("c1").is_some()).await;
                assert_eq!(again.with("c1", |s| s.behind.len()), Some(1));
            } else {
                ticks(&again, "given up", || {
                    again.with("c1", |s| s.behind.len()) == Some(0)
                })
                .await;
                assert_eq!(
                    crate::cli::worker::tests_support::notices(&again),
                    [crate::cli::steer::LOST]
                );
            }
            again.stop();
        }
    }

    // Prevents: "Allow once" kept for the call the person denied, when the
    // equal one that ended first was the allowed one (PR #2556 review).
    #[tokio::test]
    async fn equal_calls_answered_in_different_ways_keep_no_answer() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        called(&w, "toolu_1", SHARED, "0000-demo").await;
        called(&w, "toolu_2", SHARED, "0000-demo").await;
        asked(&w, "cc_p_1", SHARED, "0000-demo", Some(Decision::AllowOnce));
        asked(
            &w,
            "cc_p_2",
            SHARED,
            "0000-demo",
            Some(Decision::Deny { message: None }),
        );
        call_over(&w, "toolu_2").await;
        assert_eq!(w.with("c1", |s| s.asked.len()), Some(0));
        w.stop();
    }

    // Prevents: a card turned down opening again and again, words of the
    // person's typed into a list, or the way to the terminal lost.
    #[tokio::test]
    async fn an_answer_that_is_no_option_leaves_the_dialog_to_the_terminal() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), "Bash command").unwrap();
        attached(&w).await;
        drawn(&w, "Bash command").await;
        let turn = |id: &str| {
            w.with("c1", |s| {
                s.turn = Some(crate::cli::sess::Turn::new(id, now_ms()))
            })
        };
        turn("t1");
        let question = terminal_card_opened(&w).await;
        w.on_answer(json!({
            "session_id": "c1", "question_id": question,
            "answers": [{ "header": "Claude Code", "other": "run it later" }], "dismissed": false,
        }))
        .await;
        until("the card let go", || {
            w.with("c1", |s| s.term_card.is_none() && s.hooks_in_flight == 0) == Some(true)
        })
        .await;
        turn("t2");
        let next = terminal_card_opened(&w).await;
        assert!(next.starts_with(TERM_PREFIX), "{next}");
        assert_eq!(chose(root), Vec::<String>::new());
        let needs = w.needs_list(&Default::default());
        assert_eq!(needs["needs"][0]["answer_in"], "terminal");
        assert_eq!(needs["needs"][1]["outcome"], "turned_down");
        w.stop();
    }

    // Prevents: a terminal card kept for a dialog answered in the terminal
    // when the next dialog took its place before the tick looked: the card
    // stayed about the old one, and the new one got none (PR #2225 review).
    // The turn that follows the answer ends when the next card opens, so it
    // does not run on while Claude Code waits (VPS, 2026-12-14).
    #[tokio::test]
    async fn a_terminal_card_goes_when_another_dialog_takes_its_place() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), "Bash command").unwrap();
        attached(&w).await;
        w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms()))
        });
        drawn(&w, "Bash command").await;
        let first = terminal_card_opened(&w).await;
        until("the asking turn ended", || ended(&w, "t1")).await;
        // Another dialog, the same frame: another file.
        std::fs::write(root.join("held"), "Overwrite file src/other.ts").unwrap();
        w.pane("c1").unwrap().write(b"x").unwrap();
        drawn(&w, "src/other.ts").await;
        w.terminal_tick().await;
        w.terminal_tick().await;
        assert_eq!(
            withdrawn(&w),
            vec![(first.clone(), WITHDRAW_IN_TERMINAL.to_string())]
        );
        // The first was answered there: Claude Code went on, in a turn.
        until("the turn after the answer", || {
            wakes(&w) == ["Answered in the terminal."]
        })
        .await;
        // That turn (the harness starts it), then the new dialog's own card,
        // the line above it blinking, which ends it.
        w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new("t2", now_ms()))
        });
        let second = card_opened(&w, true).await;
        assert_ne!(first, second);
        until("the turn ended by the card", || ended(&w, "t2")).await;
        w.stop();
    }

    // Prevents: a terminal card held back for minutes, then withdrawn as
    // "replaced" a second after it opened, over and over, while the same
    // read_all_comments dialog waited and the Chat showed the conversation
    // working (VPS, 2026-12-14): the "● Calling …" above the dialog's frame
    // blinks, and the tick read every blink as another dialog.
    #[tokio::test]
    async fn a_blink_above_the_dialog_keeps_its_terminal_card() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(
            root.join("held"),
            "Claude Artifacts — Read All Comments Tool: (MCP)",
        )
        .unwrap();
        attached(&w).await;
        w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms()))
        });
        // A blink between any two looks: the card opens all the same...
        let question = card_opened(&w, true).await;
        // ...and stays while its dialog waits.
        for _ in 0..4 {
            blink(&w).await;
            w.terminal_tick().await;
        }
        assert!(withdrawn(&w).is_empty(), "{:?}", withdrawn(&w));
        assert_eq!(
            w.with("c1", |s| s.term_card.clone().map(|(q, _)| q)),
            Some(Some(question))
        );
        // The conversation waits on the person, in no turn.
        until("the asking turn ended", || ended(&w, "t1")).await;
        assert!(wakes(&w).is_empty(), "{:?}", wakes(&w));
        w.stop();
    }

    // Prevents: a terminal card held back, or withdrawn, while the person
    // moves the selection in the terminal: the dialog is timed and compared
    // by its identity, which no selection changes.
    #[tokio::test]
    async fn a_selection_moved_in_the_terminal_keeps_its_card() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), "Bash command").unwrap();
        attached(&w).await;
        w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms()))
        });
        drawn(&w, "Bash command").await;
        let pane = w.pane("c1").unwrap();
        let mut down = true;
        let mut select = || {
            let (key, row) = if down {
                (DOWN, "❯ 2. No")
            } else {
                (UP, "❯ 1. Yes")
            };
            down = !down;
            pane.write(key).unwrap();
            row
        };
        let end = now_ms() + 10_000;
        while w.with("c1", |s| s.term_card.is_none()) == Some(true) {
            assert!(now_ms() < end, "no terminal card while the selection moves");
            w.terminal_tick().await;
            let row = select();
            until("the selection moved", || pane.screen().contains(row)).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let question = w.with("c1", |s| s.term_card.clone()).flatten().unwrap().0;
        for _ in 0..4 {
            let row = select();
            until("the selection moved", || pane.screen().contains(row)).await;
            w.terminal_tick().await;
        }
        assert!(withdrawn(&w).is_empty(), "{:?}", withdrawn(&w));
        assert_eq!(
            w.with("c1", |s| s.term_card.clone().map(|(q, _)| q)),
            Some(Some(question))
        );
        w.stop();
    }

    // Prevents: a terminal card withdrawn, and a turn opened as if it was
    // answered, while its dialog still waited: Claude Code draws a hint in
    // place of the dialog's footer ("ctrl+d again to cancel", VPS,
    // 2026-12-14) for as long as it likes, and a client that attaches gets
    // a redraw one look may catch halfway. Its dialog closing still
    // withdraws it, and Claude Code goes on in a turn.
    #[tokio::test]
    async fn a_hint_or_a_half_drawn_screen_keeps_the_terminal_card() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), "Bash command").unwrap();
        attached(&w).await;
        w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms()))
        });
        drawn(&w, "Bash command").await;
        let question = terminal_card_opened(&w).await;
        until("the asking turn ended", || ended(&w, "t1")).await;
        let pane = w.pane("c1").unwrap();
        let again = |pane: &Pane| {
            // Any other key draws the dialog whole again.
            pane.write(b"r").unwrap();
        };
        // The hint, for many looks.
        pane.write(b"d").unwrap();
        drawn(&w, "ctrl+d again").await;
        for _ in 0..5 {
            w.terminal_tick().await;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        again(&pane);
        until("the footer drawn again", || {
            pane.screen().contains("esc to cancel")
        })
        .await;
        w.terminal_tick().await;
        // A screen caught halfway, one look at a time.
        for _ in 0..2 {
            pane.write(b"c").unwrap();
            until("the screen blanked", || {
                !pane.screen().contains("Bash command")
            })
            .await;
            w.terminal_tick().await;
            again(&pane);
            drawn(&w, "esc to cancel").await;
            w.terminal_tick().await;
        }
        assert!(withdrawn(&w).is_empty(), "{:?}", withdrawn(&w));
        assert_eq!(
            w.with("c1", |s| s.term_card.clone().map(|(q, _)| q)),
            Some(Some(question.clone()))
        );
        assert!(wakes(&w).is_empty(), "{:?}", wakes(&w));
        // Answered in the terminal: gone on the second look.
        pane.write(b"\r").unwrap();
        drawn(&w, "? for shortcuts").await;
        w.terminal_tick().await;
        assert!(withdrawn(&w).is_empty(), "{:?}", withdrawn(&w));
        w.terminal_tick().await;
        assert_eq!(
            withdrawn(&w),
            vec![(question, WITHDRAW_IN_TERMINAL.to_string())]
        );
        until("Claude Code goes on in a turn", || {
            wakes(&w) == ["Answered in the terminal."]
        })
        .await;
        w.stop();
    }

    // Prevents: a dialog under a hint in place of its footer timed anew
    // or dropped while its card opens, so its card waited for the hint to
    // go (however long it shows).
    #[tokio::test]
    async fn a_dialog_under_a_hint_gets_its_terminal_card() {
        for during_list in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let root = root.path();
            let w = worker(root);
            std::fs::write(root.join("held"), "Bash command").unwrap();
            attached(&w).await;
            w.with("c1", |s| {
                s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms()))
            });
            drawn(&w, "Bash command").await;
            let pane = w.pane("c1").unwrap();
            by_hand(&w);
            if during_list {
                let pane = pane.clone();
                crate::cli::worker::tests_support::reply(&w, "harness::ask::list", move |_| {
                    pane.write(b"d").unwrap();
                    let end = now_ms() + 3_000;
                    while !pane.screen().contains("ctrl+d again") && now_ms() < end {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    json!({ "entries": [] })
                });
            } else {
                w.terminal_tick().await;
                pane.write(b"d").unwrap();
                drawn(&w, "ctrl+d again").await;
            }
            let end = now_ms() + 3_000;
            let opened = loop {
                w.terminal_tick().await;
                let open = crate::cli::worker::tests_support::calls(&w)
                    .into_iter()
                    .find(|(f, _)| f == "harness::ask::open");
                if let Some((_, p)) = open {
                    break p;
                }
                assert!(now_ms() < end, "no card under the hint ({during_list})");
                tokio::time::sleep(Duration::from_millis(100)).await;
            };
            assert!(pane.screen().contains("ctrl+d again"));
            assert_eq!(opened["request"]["terminal"]["reason"], "permission prompt");
            w.stop();
        }
    }

    // Prevents: a hook card withdrawn as answered in the terminal, and a
    // turn opened, while Claude Code shows a hint in place of its dialog's
    // footer: the dialog still waits.
    #[tokio::test]
    async fn a_hint_in_place_of_the_footer_is_no_answer_in_the_terminal() {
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
            tokio::spawn(async move { w.answered_in_terminal("c1", TOOL, &json!({})).await })
        };
        tokio::time::sleep(Duration::from_millis(400)).await;
        let pane = w.pane("c1").unwrap();
        pane.write(b"d").unwrap();
        drawn(&w, "ctrl+d again").await;
        tokio::time::sleep(Duration::from_millis(WATCH_MS * 6)).await;
        assert!(!watch.is_finished(), "{}", pane.screen());
        pane.write(b"r").unwrap();
        drawn(&w, "esc to cancel").await;
        pane.write(b"\r").unwrap();
        let seen = tokio::time::timeout(Duration::from_secs(5), watch)
            .await
            .expect("seen")
            .unwrap();
        assert_eq!(seen, Some(CLOSED_IN_TERMINAL));
        w.stop();
    }

    // Prevents: a failed relay reported closed in the terminal (and its
    // dialog carded again) while Claude Code shows a hint in place of the
    // dialog's footer.
    #[tokio::test]
    async fn a_hint_in_place_of_the_footer_does_not_close_a_failed_relay() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), "Bash command").unwrap();
        attached(&w).await;
        drawn(&w, "Bash command").await;
        let pane = w.pane("c1").unwrap();
        let dialog = pane::permission_dialog(&pane.screen()).map(|d| pane::dialog_identity(&d));
        w.with("c1", |s| {
            s.failed_relays.push(crate::cli::sess::FailedRelay {
                question: "cc_p_h".into(),
                tool: "Bash".into(),
                label: "Run npm test".into(),
                decision: Decision::AllowOnce,
                at_ms: now_ms(),
                dialog,
                closed: None,
                reports: 0,
                next_report_ms: 0,
            })
        });
        pane.write(b"d").unwrap();
        drawn(&w, "ctrl+d again").await;
        w.terminal_tick().await;
        w.terminal_tick().await;
        assert_eq!(
            w.with("c1", |s| s.failed_relays[0].closed.clone()),
            Some(None)
        );
        assert!(relays(&w).is_empty(), "{:?}", relays(&w));
        w.stop();
    }

    // Prevents: a Stop pressed on the terminal card while Claude Code
    // showed a hint in place of its dialog's footer, or a redraw torn
    // halfway, doing nothing; and one whose dialog was answered in the
    // terminal just before saying nothing the person sees (a notice tagged
    // with the card is hidden by apps that show its relay state).
    #[tokio::test]
    async fn a_stop_waits_for_its_dialog_drawn_whole_and_says_when_it_went() {
        for case in ["hint", "torn", "closed"] {
            let root = tempfile::tempdir().unwrap();
            let root = root.path();
            let w = worker(root);
            std::fs::write(root.join("held"), "Bash command").unwrap();
            attached(&w).await;
            w.with("c1", |s| {
                s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms()))
            });
            drawn(&w, "Bash command").await;
            let pane = w.pane("c1").unwrap();
            let dialog = pane::open_dialog(&pane.screen()).unwrap();
            let request = terminal_card("dialog", None, &dialog);
            w.with("c1", |s| {
                s.term_card = Some(("cc_term_t".into(), dialog.clone()))
            });
            let card = {
                let w = w.clone();
                tokio::spawn(async move {
                    w.run_terminal_card("c1", "cc_term_t", request, &dialog)
                        .await
                })
            };
            until("the card waits", || {
                w.with("c1", |s| !s.asks.is_empty()) == Some(true)
            })
            .await;
            match case {
                "hint" => {
                    pane.write(b"d").unwrap();
                    drawn(&w, "ctrl+d again").await;
                }
                "torn" => {
                    pane.write(b"t").unwrap();
                    drawn(&w, "torn row").await;
                    // Read as another dialog for now.
                    assert!(pane::open_dialog(&pane.screen()).is_some());
                }
                _ => {
                    pane.write(b"\r").unwrap();
                    drawn(&w, "? for shortcuts").await;
                }
            }
            w.on_answer(json!({
                "session_id": "c1", "question_id": "cc_term_t",
                "answers": [{ "header": "Terminal", "choice": TERM_STOP }], "dismissed": false,
            }))
            .await;
            if case != "closed" {
                tokio::time::sleep(Duration::from_millis(300)).await;
                pane.write(b"r").unwrap();
            }
            card.await.unwrap();
            tokio::time::sleep(Duration::from_millis(600)).await;
            let escaped = calls(root).iter().any(|c| c == "escape");
            let notices = crate::cli::worker::tests_support::notices(&w);
            if case == "closed" {
                assert!(!escaped, "{:?}", calls(root));
                assert!(
                    notices.iter().any(|n| n.contains("closed before Stop")),
                    "{notices:?}"
                );
                let tagged = crate::cli::worker::tests_support::calls(&w)
                    .into_iter()
                    .filter(|(f, p)| {
                        f == "session::append" && !p["custom"]["data"]["question_id"].is_null()
                    })
                    .count();
                assert_eq!(tagged, 0, "a notice the apps hide");
            } else {
                assert!(escaped, "{case}: {:?}", calls(root));
                assert!(notices.is_empty(), "{case}: {notices:?}");
            }
            w.stop();
        }
    }

    // Prevents (checks): a Done pressed after the dialog was answered in
    // the terminal, before the tick's second look, leaving Claude Code to go
    // on with no turn: the answer itself opens one (`on_answer`).
    #[tokio::test]
    async fn done_after_an_answer_in_the_terminal_goes_on_in_a_turn() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), "Bash command").unwrap();
        attached(&w).await;
        w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms()))
        });
        drawn(&w, "Bash command").await;
        let question = terminal_card_opened(&w).await;
        until("the asking turn ended", || ended(&w, "t1")).await;
        w.pane("c1").unwrap().write(b"\r").unwrap();
        drawn(&w, "? for shortcuts").await;
        w.terminal_tick().await;
        w.on_answer(json!({
            "session_id": "c1", "question_id": question,
            "answers": [{ "header": "Terminal", "choice": TERM_DONE }], "dismissed": false,
        }))
        .await;
        until("Claude Code goes on in a turn", || {
            wakes(&w) == ["Answer sent from the card."]
        })
        .await;
        until("the card let go", || {
            w.with("c1", |s| s.term_card.is_none()) == Some(true)
        })
        .await;
        w.terminal_tick().await;
        w.terminal_tick().await;
        assert!(withdrawn(&w).is_empty(), "{:?}", withdrawn(&w));
        assert_eq!(wakes(&w).len(), 1, "{:?}", wakes(&w));
        w.stop();
    }

    // Prevents: a terminal card opened beside an earlier worker's card for
    // the same dialog when the harness could not list the cards, or when a
    // hook arrived while the list failed (PR #2225 review).
    #[tokio::test]
    async fn no_terminal_card_opens_while_the_cards_cannot_be_listed() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), "Bash command").unwrap();
        attached(&w).await;
        w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms()))
        });
        crate::cli::worker::tests_support::reply(
            &w,
            "harness::ask::list",
            |_| json!({ "__error": "timeout" }),
        );
        drawn(&w, "Bash command").await;
        let end = now_ms() + 10_000;
        while !crate::cli::worker::tests_support::calls(&w)
            .iter()
            .any(|(f, _)| f == "harness::ask::list")
        {
            assert!(now_ms() < end, "the cards were never listed");
            w.terminal_tick().await;
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        w.terminal_tick().await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        let functions: Vec<String> = crate::cli::worker::tests_support::calls(&w)
            .into_iter()
            .map(|(f, _)| f)
            .collect();
        assert!(functions.iter().any(|f| f == "harness::ask::list"));
        assert!(
            !functions.iter().any(|f| f == "harness::ask::open"),
            "{functions:?}"
        );
        assert_eq!(w.with("c1", |s| s.term_card.clone()), Some(None));
        w.stop();
    }

    // Prevents: a resumed worker not attaching to a session whose only card
    // (a terminal card) it withdrew as stale before the harness counted it:
    // the dialog still waits, and with no screen no card ever opens for it
    // again (PR #2225 review).
    #[tokio::test]
    async fn a_resumed_worker_watches_a_dialog_whose_card_it_withdrew() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), "Bash command").unwrap();
        crate::cli::worker::tests_support::reply(
            &w,
            "harness::status",
            |_| json!({ "status": "idle", "open_asks": 0 }),
        );
        crate::cli::worker::tests_support::reply(
            &w,
            "harness::ask::list",
            |_| json!({ "entries": [{ "question_id": "cc_term_old", "state": "open" }] }),
        );
        assert!(w.pane("c1").is_none());
        w.resume_turns().await;
        assert!(w.pane("c1").is_some(), "{:?}", calls(root));
        w.stop();
    }

    // Prevents: an answer's keys going to a dialog drawn while it moved the
    // selection (the next call's, whose Enter would take the old answer)
    // (PR #2225 review).
    #[tokio::test]
    async fn no_key_goes_to_a_dialog_drawn_in_the_middle_of_an_answer() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), "Bash command").unwrap();
        attached(&w).await;
        drawn(&w, "Bash command").await;
        let pane = w.pane("c1").unwrap();
        let looks = std::sync::atomic::AtomicUsize::new(0);
        let answered = choose(
            &pane,
            "No",
            |o| o.starts_with("No"),
            DOWN,
            |_| looks.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0,
        )
        .await;
        assert!(
            answered
                .as_ref()
                .is_err_and(|e| e.contains("another dialog")),
            "{answered:?}"
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(chose(root).is_empty(), "{:?}", calls(root));
        w.stop();
    }

    // Prevents: a terminal card opened for a dialog the person answered in
    // the terminal while the open cards were listed (PR #2225 review).
    #[tokio::test]
    async fn no_terminal_card_opens_for_a_dialog_answered_during_the_list() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("held"), "Bash command").unwrap();
        attached(&w).await;
        drawn(&w, "Bash command").await;
        w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms()))
        });
        let pane = w.pane("c1").unwrap();
        crate::cli::worker::tests_support::reply(&w, "harness::ask::list", move |_| {
            // Answered in the terminal while the list is out.
            pane.write(b"\r").unwrap();
            let end = now_ms() + 3_000;
            while pane::open_dialog(&pane.screen()).is_some() && now_ms() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
            json!({ "entries": [] })
        });
        let end = now_ms() + 10_000;
        while !crate::cli::worker::tests_support::calls(&w)
            .iter()
            .any(|(f, _)| f == "harness::ask::list")
        {
            assert!(now_ms() < end, "the cards were never listed");
            w.terminal_tick().await;
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        let functions: Vec<String> = crate::cli::worker::tests_support::calls(&w)
            .into_iter()
            .map(|(f, _)| f)
            .collect();
        assert!(
            !functions.iter().any(|f| f == "harness::ask::open"),
            "{functions:?}"
        );
        assert_eq!(w.with("c1", |s| s.term_card.clone()), Some(None));
        w.stop();
    }

    /// A failed relay of `question` whose dialog went, its outcome not
    /// reported yet.
    fn closed_relay(question: &str) -> FailedRelay {
        FailedRelay {
            question: question.into(),
            tool: TOOL.into(),
            label: "Read all comments".into(),
            decision: Decision::AllowOnce,
            at_ms: now_ms(),
            dialog: None,
            closed: Some(CLOSED_IN_TERMINAL.into()),
            reports: 1,
            next_report_ms: 0,
        }
    }

    // Prevents: a relay report the harness is slow to take holding up the
    // tick every conversation's dialogs wait on, and a second report of the
    // same card sent while the first is out (PR #2225 review).
    #[tokio::test]
    async fn relay_reports_go_off_the_tick_one_at_a_time() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = sent.clone();
        crate::cli::worker::tests_support::reply(&w, "harness::ask::relay", move |_| {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            json!({ "__error": "timeout" })
        });
        w.with("c1", |s| s.failed_relays.push(closed_relay("cc_p_q")));
        w.terminal_tick().await;
        // Sent off, not awaited: still out once the tick is done.
        assert_eq!(
            w.with("c1", |s| s.failed_relays[0].next_report_ms),
            Some(u64::MAX)
        );
        w.terminal_tick().await;
        reports_sent(&w).await;
        assert_eq!(sent.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(w.with("c1", |s| s.failed_relays[0].reports), Some(2));
    }

    // Prevents: an outcome the harness has not taken evicted by newer
    // failed relays (its card then answers Try again `not_found`), or a
    // new failed relay evicted in its place (PR #2225 review).
    #[tokio::test]
    async fn unreported_outcomes_are_not_evicted() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        for n in 0..FAILED_KEPT {
            w.keep_failed("c1", closed_relay(&format!("cc_p_c{n}")));
        }
        let open = |q: &str| FailedRelay {
            closed: None,
            ..closed_relay(q)
        };
        for n in 0..=FAILED_KEPT {
            w.keep_failed("c1", open(&format!("cc_p_o{n}")));
        }
        let kept: Vec<String> = w
            .with("c1", |s| {
                s.failed_relays.iter().map(|f| f.question.clone()).collect()
            })
            .unwrap();
        assert_eq!(kept.len(), 2 * FAILED_KEPT, "{kept:?}");
        assert!(kept.iter().any(|q| q == "cc_p_c0"), "{kept:?}");
        assert!(!kept.iter().any(|q| q == "cc_p_o0"), "{kept:?}");
        assert!(kept.iter().any(|q| q == &format!("cc_p_o{FAILED_KEPT}")));
    }

    // Prevents: a second Try again sent while the first answers the dialog
    // reporting what the screen shows after (closed in the terminal) over
    // the first's "allowed" (PR #2225 review).
    #[tokio::test]
    async fn two_try_agains_at_once_give_one_outcome() {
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
        drawn(&w, "Read All Comments").await;
        let outcome = w
            .relay_permission(
                "c1",
                "cc_p_9",
                TOOL,
                "Read all comments",
                Decision::AllowOnce,
                w.raised_dialog("c1", TOOL, &json!({})),
            )
            .await;
        assert!(matches!(outcome, Relayed::Failed(_)), "{outcome:?}");
        std::fs::remove_file(root.join("stuck")).unwrap();
        let (a, b) = tokio::join!(w.retry_relay("c1", "cc_p_9"), w.retry_relay("c1", "cc_p_9"));
        assert_eq!(a.unwrap(), json!({ "state": "applied" }));
        assert_eq!(b.unwrap(), json!({ "state": "applied" }));
        assert_eq!(chose(root), ["chose Yes"]);
        let applied: Vec<Value> = relays(&w)
            .into_iter()
            .filter(|r| r.0 == "applied")
            .map(|r| r.3)
            .collect();
        assert_eq!(applied, [json!("allowed")]);
        w.stop();
    }

    // Prevents: a relay answering a dialog drawn after its card's (the next
    // call of the same tool, whose card had not opened yet) with the old
    // answer, or a dialog no card was seen raised by (PR #2225 review).
    #[tokio::test]
    async fn a_relay_answers_only_the_dialog_its_card_was_raised_by() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(
            root.join("held"),
            "Claude Artifacts — Read All Comments Tool: (MCP)",
        )
        .unwrap();
        attached(&w).await;
        drawn(&w, "Read All Comments").await;
        let earlier = Some("Tool use\nan earlier call".to_string());
        let outcome = w
            .relay_permission(
                "c1",
                "cc_p_a",
                TOOL,
                "Read all comments",
                Decision::AllowOnce,
                earlier,
            )
            .await;
        // What the terminal shows, never the answer it did not see taken.
        assert_eq!(outcome, Relayed::Applied(CLOSED_IN_TERMINAL.into()));
        assert!(chose(root).is_empty(), "{:?}", calls(root));
        let outcome = w
            .relay_permission(
                "c1",
                "cc_p_b",
                TOOL,
                "Read all comments",
                Decision::AllowOnce,
                None,
            )
            .await;
        // Not known to be its dialog: no answer, no "did not take the Chat's
        // answer" with a Try again that could do nothing, and the dialog's
        // own options on a card.
        assert_eq!(outcome, Relayed::Applied(CLOSED_IN_TERMINAL.into()));
        assert!(chose(root).is_empty(), "{:?}", calls(root));
        assert!(ticked(&w, root).await, "no card for the dialog");
        w.stop();
    }

    // Prevents: a first relay whose card's dialog another took the place of
    // while it waited for Claude Code to take the answer reporting
    // `allowed`, which it never saw (PR #2225 review).
    #[tokio::test]
    async fn a_dialog_replaced_while_the_relay_waits_is_not_reported_allowed() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(
            root.join("held"),
            "Claude Artifacts — Read All Comments Tool: (MCP)",
        )
        .unwrap();
        attached(&w).await;
        drawn(&w, "Read All Comments").await;
        let pane = w.pane("c1").unwrap();
        let raised = w.raised_dialog("c1", TOOL, &json!({}));
        assert!(raised.is_some());
        let relay = w.relay_permission(
            "c1",
            "cc_p_r",
            TOOL,
            "Read all comments",
            Decision::AllowOnce,
            raised,
        );
        let replace = async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            std::fs::write(
                root.join("held"),
                "Claude Artifacts — Read All Comments Tool: (MCP) for another call",
            )
            .unwrap();
            pane.write(b"x").unwrap();
        };
        let (outcome, ()) = tokio::join!(relay, replace);
        assert_eq!(outcome, Relayed::Applied(CLOSED_IN_TERMINAL.into()));
        assert!(chose(root).is_empty(), "{:?}", calls(root));
        w.stop();
    }

    // Prevents: a second Try again sent while the first one's outcome is
    // being reported answering not_found (the record taken away before the
    // report came back) (PR #2225 review).
    #[tokio::test]
    async fn a_try_again_keeps_its_record_until_its_report_returns() {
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
        drawn(&w, "Read All Comments").await;
        let outcome = w
            .relay_permission(
                "c1",
                "cc_p_9",
                TOOL,
                "Read all comments",
                Decision::AllowOnce,
                w.raised_dialog("c1", TOOL, &json!({})),
            )
            .await;
        assert!(matches!(outcome, Relayed::Failed(_)), "{outcome:?}");
        std::fs::remove_file(root.join("stuck")).unwrap();
        // What a second Try again would find while the outcome is reported.
        let found = Arc::new(std::sync::Mutex::new(None));
        let (seen, me) = (found.clone(), Arc::downgrade(&w));
        crate::cli::worker::tests_support::reply(&w, "harness::ask::relay", move |p| {
            if p["state"] == "applied" {
                let w = me.upgrade().unwrap();
                *seen.lock().unwrap() = w.with("c1", |s| {
                    s.failed_relays
                        .iter()
                        .any(|f| f.question == "cc_p_9" && f.next_report_ms == u64::MAX)
                });
            }
            json!({})
        });
        let again = w.retry_relay("c1", "cc_p_9").await.unwrap();
        assert_eq!(again, json!({ "state": "applied" }));
        assert_eq!(*found.lock().unwrap(), Some(true));
        assert_eq!(chose(root), ["chose Yes"]);
        // Reported: gone, as a card never relayed.
        assert!(w.retry_relay("c1", "cc_p_9").await.is_err());
        w.stop();
    }

    // Prevents: a Try again and the tick both reporting one relay outcome
    // (two reports of one card, and a `failed` answer for a card the other
    // one updated) (PR #2225 review).
    #[tokio::test]
    async fn the_tick_and_a_try_again_never_report_one_outcome_twice() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = sent.clone();
        crate::cli::worker::tests_support::reply(&w, "harness::ask::relay", move |_| {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            json!({})
        });
        let sent = move || sent.load(std::sync::atomic::Ordering::SeqCst);
        // While a Try again runs, the tick's report waits for it.
        let retrying = w.with("c1", |s| s.retrying.clone()).unwrap();
        let running = retrying.lock().await;
        w.with("c1", |s| s.failed_relays.push(closed_relay("cc_p_q")));
        w.terminal_tick().await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(sent(), 0);
        drop(running);
        reports_sent(&w).await;
        assert_eq!(sent(), 1);
        // A Try again that reported first: the tick's report, still to go,
        // sends nothing.
        w.with("c1", |s| s.failed_relays.push(closed_relay("cc_p_r")));
        w.terminal_tick().await;
        let again = w.retry_relay("c1", "cc_p_r").await.unwrap();
        assert_eq!(again, json!({ "state": "applied" }));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(sent(), 2);
        assert_eq!(w.with("c1", |s| s.failed_relays.len()), Some(0));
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
        // What the terminal shows reads as it is: no bidi or zero-width
        // character turns a server's name around.
        let tricky = "│ Run \u{202E}hs.lla\u{202C}\u{200B} now? │\n❯ 1. Yes";
        let card = terminal_card("dialog", None, tricky);
        assert_eq!(card["about"]["why"], "Run hs.lla now?");
        assert_eq!(card["terminal"]["dialog"], "Run hs.lla now?\n❯ 1. Yes");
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
