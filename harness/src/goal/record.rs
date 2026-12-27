//! What is known about a goal, and what one check makes of it. No I/O.

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::types::turn::TurnRecord;

/// Turns a goal runs before it asks the person. Resume gives as many again.
pub const MAX_TURNS: u32 = 25;
/// Checks in a row that find the same missing: the agent makes no progress.
const SAME_REASONS: u32 = 3;
/// Checks in a row that nobody answered.
const FAILED_CHECKS: u32 = 2;
/// What a goal says that waits for an answer.
pub(super) const WAITS_FOR_ANSWER: &str = "The goal waits for your answer.";
/// How much of a long goal clients get. The record keeps all of it.
const SHOWN_CHARS: usize = 2_000;

/// Where a goal stands. `ended` is only ever an answer: the record of an
/// ended goal is gone, and so is its metadata key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GoalStatus {
    Active,
    Waiting,
    Paused,
    Met,
    Ended,
}

/// Why a goal waits, is paused or ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GoalWhy {
    Question,
    Permission,
    Person,
    TurnLimit,
    SameReason,
    CheckFailed,
    Budget,
    UsageLimit,
    TurnFailed,
    NotStarted,
    MessagesWait,
    Restart,
    Stopped,
    Cleared,
    FreshSession,
}

/// What the last check said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalCheck {
    /// `null`: the model couldn't tell. Only `true` means met.
    pub met: Option<bool>,
    /// What shows that the goal is met, or what is missing.
    pub reason: String,
    /// When, in unix milliseconds.
    pub at: i64,
}

/// The record. Its number of writes (`revision`) makes every write a new
/// value, so a compare-and-set can't take one state for another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Goal {
    pub id: String,
    pub session_id: String,
    pub objective: String,
    /// The transcript entry of the message that set it, and its name in the
    /// queue while it waits there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    pub status: GoalStatus,
    /// The turn it is at, from 1. Only a turn the goal itself starts counts.
    pub turn: u32,
    pub max_turns: u32,
    pub started_at: i64,
    /// When the person set it or last let it go on, as a
    /// [`crate::locks::TurnCancels::tick`]: a stop from before is not about it.
    pub asked_at: i64,
    /// `asked_at` of the message that set it: a turn that took that message
    /// in works on the goal.
    pub set_at: i64,
    /// Checks a model answered.
    pub checks: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_check: Option<GoalCheck>,
    /// How many checks in a row found the same missing.
    pub same_reason: u32,
    /// How many checks in a row got no answer.
    pub failed_checks: u32,
    /// What the checks cost. Whole millionths of a dollar: a float might not
    /// compare equal once it was stored.
    pub cost_micros: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<GoalWhy>,
    /// `why` in one plain sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Set while it waits for the answer to a question the agent asked in its
    /// reply, not on a card: when, as a [`crate::locks::TurnCancels::tick`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_at: Option<i64>,
    pub revision: u64,
    /// Counts how often a person let it go on: what a job began before is void.
    pub run: u32,
    /// The last turn whose end was dealt with. One job per turn, whoever
    /// hears of its end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_turn: Option<String>,
    /// The turn that the last one the goal started follows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub followed_turn: Option<String>,
    /// [`super::Goals::process`] of the harness where the person last asked.
    pub process: String,
}

/// A chat's goal, for clients: the session metadata key `goal`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GoalView {
    pub id: String,
    /// The chat the goal runs in. A fork copies the metadata: a key that
    /// names another chat is no goal of this one.
    pub session_id: String,
    /// What to reach, in the person's words. A long one is cut.
    pub objective: String,
    /// The entry id of the message that set it, also while that waits in the
    /// queue, where its text is the objective alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    pub status: GoalStatus,
    /// The turn it is at, from 1.
    pub turn: u32,
    pub max_turns: u32,
    /// Unix milliseconds.
    pub started_at: i64,
    /// Checks a model answered.
    pub checks: u32,
    /// What the checks cost, as far as their providers say.
    pub cost_usd: f64,
    /// The last check a model answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_check: Option<GoalCheck>,
    /// Why it waits, is paused or ended. Absent while it runs and once met.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<GoalWhy>,
    /// The same in one plain sentence, also when it is met. Absent while it
    /// runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// A model's answer to a check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Checked {
    pub met: Option<bool>,
    /// The agent waits for the person's answer.
    pub asks: bool,
    pub reason: String,
    pub cost_micros: u64,
}

impl Goal {
    pub fn view(&self) -> GoalView {
        GoalView {
            id: self.id.clone(),
            session_id: self.session_id.clone(),
            objective: head(&self.objective, SHOWN_CHARS),
            message_id: self.message_id.clone(),
            status: self.status,
            turn: self.turn,
            max_turns: self.max_turns,
            started_at: self.started_at,
            checks: self.checks,
            cost_usd: self.cost_micros as f64 / 1_000_000.0,
            last_check: self.last_check.clone(),
            why: self.why,
            message: self.message.clone(),
        }
    }

    /// Whether it goes on by itself, now or once the person answered.
    pub fn is_live(&self) -> bool {
        matches!(self.status, GoalStatus::Active | GoalStatus::Waiting)
    }

    /// Whether `now` is still what this copy was read as, whatever was
    /// written beside it. Anything else is no longer this copy's to change.
    pub fn is_still(&self, now: &Goal) -> bool {
        let place = |goal: &Goal| (goal.run, goal.turn, goal.status);
        self.id == now.id && place(self) == place(now) && self.ended_turn == now.ended_turn
    }

    /// Whether `turn` works on this goal: it took in the message that set it,
    /// or it started since. One that was ending just then says nothing about it.
    pub fn is_worked_on_by(&self, turn: &TurnRecord) -> bool {
        turn.written_at >= Some(self.set_at) || turn.created_at >= self.started_at
    }

    /// Whether it still waits for the answer to a question in the agent's
    /// reply, after a turn or a message with this `written_at`: only what the
    /// person writes after the question answers it.
    pub fn still_asks(&self, written_at: Option<i64>) -> bool {
        self.status == GoalStatus::Waiting
            && self.question_at.is_some_and(|at| written_at <= Some(at))
    }

    /// It goes on: the person said something, so what was missing before may
    /// be missing again.
    pub fn active(&self) -> Goal {
        Goal {
            status: GoalStatus::Active,
            question_at: None,
            same_reason: 0,
            why: None,
            message: None,
            ..self.clone()
        }
    }

    pub fn because(&self, status: GoalStatus, why: GoalWhy, message: impl Into<String>) -> Goal {
        Goal {
            status,
            why: Some(why),
            message: Some(message.into()),
            ..self.clone()
        }
    }

    /// The goal after a check. `Err`: nobody could check, and why.
    pub(super) fn after_check(&self, checked: &Result<Checked, String>, now_ms: i64) -> Goal {
        let paused = |goal: Goal, why: GoalWhy, message: String| {
            goal.because(GoalStatus::Paused, why, message)
        };
        let checked = match checked {
            Ok(checked) => checked,
            Err(error) => {
                let goal = Goal {
                    failed_checks: self.failed_checks + 1,
                    ..self.clone()
                };
                if goal.failed_checks < FAILED_CHECKS {
                    return goal;
                }
                let message =
                    format!("The goal is paused: nobody could check whether it is met ({error}).");
                return paused(goal, GoalWhy::CheckFailed, message);
            }
        };
        let again = self
            .last_check
            .as_ref()
            .is_some_and(|last| last.met != Some(true) && is_same(&last.reason, &checked.reason));
        let goal = Goal {
            checks: self.checks + 1,
            failed_checks: 0,
            same_reason: if again { self.same_reason + 1 } else { 1 },
            cost_micros: self.cost_micros.saturating_add(checked.cost_micros),
            last_check: Some(GoalCheck {
                met: checked.met,
                reason: checked.reason.clone(),
                at: now_ms,
            }),
            ..self.clone()
        };
        let reason = sentence(&checked.reason);
        if checked.met == Some(true) {
            return Goal {
                status: GoalStatus::Met,
                why: None,
                message: Some(format!("The model says the goal is met: {reason}")),
                ..goal
            };
        }
        // The next turn would answer for the person. What they write starts one,
        // and its end is checked again.
        if checked.asks {
            return goal.because(GoalStatus::Waiting, GoalWhy::Question, WAITS_FOR_ANSWER);
        }
        if goal.same_reason >= SAME_REASONS {
            let message = format!(
                "The goal is paused: {SAME_REASONS} checks in a row found the same missing. {reason}"
            );
            return paused(goal, GoalWhy::SameReason, message);
        }
        if goal.turn >= goal.max_turns {
            let message = format!(
                "The goal is paused after {} turns. The last check said: {reason}",
                goal.turn
            );
            return paused(goal, GoalWhy::TurnLimit, message);
        }
        goal
    }
}

/// Whether two checks found the same missing. A model words it anew each
/// time, so they are the same when they share at least three quarters of the
/// words of the one with more: no case, no punctuation, each word once.
///
/// Rather too strict: a number ("3 tests fail", "2 tests fail") or a name out
/// of the code (`empty_input`, `src/page.rs`) that changed is progress, however
/// much else stays.
pub(super) fn is_same(one: &str, other: &str) -> bool {
    let (one, other) = (words(one), words(other));
    let shared = one.intersection(&other).count();
    let most = one.len().max(other.len());
    let names = |words: &BTreeSet<String>| -> Vec<String> {
        words.iter().filter(|word| is_name(word)).cloned().collect()
    };
    most > 0 && shared * 4 >= most * 3 && names(&one) == names(&other)
}

fn words(text: &str) -> BTreeSet<String> {
    text.to_lowercase()
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// A number, or a word with a mark inside that sentences don't have.
fn is_name(word: &str) -> bool {
    word.chars()
        .any(|c| c.is_numeric() || !(c.is_alphanumeric() || matches!(c, '-' | '\'' | '’')))
}

/// `text` as a whole sentence.
pub(super) fn sentence(text: &str) -> String {
    let text = text.trim();
    match text.ends_with(['.', '!', '?', '…', '。', '！', '？']) {
        true => text.to_string(),
        false => format!("{text}."),
    }
}

/// The first `max` characters of `text`, and "…" when there were more.
pub(super) fn head(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", text[..at].trim_end()),
        None => text.to_string(),
    }
}

/// The last `max` characters of `text`.
pub(super) fn tail(text: &str, max: usize) -> &str {
    match text.char_indices().rev().nth(max.saturating_sub(1)) {
        Some((at, _)) => &text[at..],
        None => text,
    }
}
