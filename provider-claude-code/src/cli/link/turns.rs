//! Whose turn Claude Code's messages belong to, when a turn begins and ends,
//! and how. No clock and no connection: what was sent and what came goes in,
//! what follows from it comes out, so every rule is tested on recorded
//! conversations.
//!
//! Claude Code names the messages it answers: `command_lifecycle` says when it
//! has one and when it reads it, and its replies carry `user_message_uuids`.
//! Older versions name none; there the order decides.

use super::failure::{Failure, failure};
use serde_json::Value;

/// A turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Id {
    /// The answer to the message with this id.
    Message(String),
    /// One Claude Code began by itself: a command in the background ended, a
    /// wake-up was due, another session wrote. Counted from 1.
    Own(u64),
}

/// How a turn ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    Done,
    /// Somebody stopped it: this worker for the person ([`Turns::stop`]), or
    /// Claude Code.
    Stopped {
        by_person: bool,
    },
    Failed(Failure),
}

/// What follows from a message of Claude Code's.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Began(Id),
    /// The message is part of this turn.
    Said(Id),
    /// Claude has read this one, sent into the running turn.
    Read(String),
    /// Claude Code took this one and will never read it. It has to be sent
    /// again, under a new id.
    Unread(String),
    /// The provider refused, and Claude Code asks again: the attempt of `of`
    /// that comes in `wait_ms`.
    Again {
        attempt: u64,
        of: u64,
        wait_ms: u64,
    },
    Ended(Id, End),
}

#[derive(Debug)]
struct Open {
    id: Id,
    /// The messages this turn answers.
    answers: Vec<String>,
    /// Sent into it and not read yet.
    unread: Vec<String>,
    /// The answer is there, but a message is still unread: the turn goes on
    /// with it, or ends like this.
    held: Option<End>,
    /// What the last reply said was wrong (`error`).
    error: Option<String>,
}

#[derive(Debug, Default)]
pub struct Turns {
    /// Messages for a turn of their own, not begun yet.
    waiting: Vec<String>,
    /// Sent into the turn of the first waiting one before it began.
    early: Vec<String>,
    open: Option<Open>,
    /// Claude Code names the messages it answers.
    names: bool,
    /// The person pressed Stop.
    stopping: Option<Id>,
    /// The answer to a card ends the open turn.
    cut: bool,
    /// The plan's limit is reached, as the provider said last.
    at_limit: bool,
    own: u64,
}

impl Turns {
    /// A message was sent for a turn of its own.
    pub fn sent(&mut self, uuid: &str) {
        self.waiting.push(uuid.into());
    }

    /// A message was sent into the running turn, or the one about to begin.
    /// With none, or one that is being stopped, it gets its own.
    pub fn steered(&mut self, uuid: &str) {
        if self.stopping() {
            return self.sent(uuid);
        }
        match &mut self.open {
            Some(open) => open.unread.push(uuid.into()),
            None if self.waiting.is_empty() => self.sent(uuid),
            None => self.early.push(uuid.into()),
        }
    }

    /// The person stops the running turn, or the one about to begin. The
    /// request (`interrupt`) has to say `cancel_queued`: Claude Code would else
    /// go on with the messages this gives back as [`Step::Unread`].
    pub fn stop(&mut self) {
        self.stopping = self
            .open
            .as_ref()
            .map(|open| open.id.clone())
            .or_else(|| self.waiting.first().cloned().map(Id::Message));
    }

    /// Whether what [`Turns::stop`] was called for still runs.
    pub fn stopping(&self) -> bool {
        self.stopping.is_some()
    }

    /// The answer to a card says that the turn that asked ends (`interrupt`).
    pub fn cut_short(&mut self) {
        self.cut = self.open.is_some();
    }

    /// Whether a message sent into the running turn, or the one about to begin,
    /// was not read yet.
    pub fn unread(&self) -> bool {
        let open = self.open.as_ref();
        !self.early.is_empty() || open.is_some_and(|open| !open.unread.is_empty())
    }

    /// Whether a turn runs or is about to.
    pub fn running(&self) -> bool {
        self.open.is_some() || !self.waiting.is_empty()
    }

    /// What `message` changes, in order. News of the session (`system`)
    /// belongs to no turn, and what a sub-agent says (`parent_tool_use_id`)
    /// neither begins nor ends one.
    pub fn read(&mut self, message: &Value) -> Vec<Step> {
        let mut steps = Vec::new();
        let kind = message["type"].as_str().unwrap_or_default();
        if kind == "command_lifecycle" {
            self.names = true;
            if let Some(uuid) = message["command_uuid"].as_str() {
                match message["state"].as_str().unwrap_or_default() {
                    "started" => self.started(uuid, &mut steps),
                    // It also completes one it never started.
                    "completed" | "cancelled" | "discarded" | "refused" => {
                        self.dropped(uuid, &mut steps);
                    }
                    _ => {}
                }
            }
            return steps;
        }
        if !message["parent_tool_use_id"].is_null() {
            return steps;
        }
        let named = named(message);
        self.names |= !named.is_empty();
        for uuid in &named {
            self.started(uuid, &mut steps);
        }
        match kind {
            "system" if message["subtype"] == "api_retry" => steps.push(Step::Again {
                attempt: message["attempt"].as_u64().unwrap_or(1),
                of: message["max_retries"].as_u64().unwrap_or(0),
                wait_ms: message["retry_delay_ms"].as_f64().unwrap_or(0.0) as u64,
            }),
            "rate_limit_event" => {
                let info = &message["rate_limit_info"];
                self.at_limit = info["status"] == "rejected" && info["isUsingOverage"] != true;
            }
            "assistant" | "stream_event" => {
                self.begin_if_none(&mut steps);
                if let Some(open) = &mut self.open {
                    if kind == "assistant" {
                        open.error = message["error"].as_str().map(str::to_string);
                    }
                    steps.push(Step::Said(open.id.clone()));
                }
            }
            "user" => steps.extend(self.open.as_ref().map(|open| Step::Said(open.id.clone()))),
            "result" => self.result(message, &named, &mut steps),
            _ => {}
        }
        steps
    }

    /// Claude Code is gone.
    pub fn gone(&mut self) -> Vec<Step> {
        let mut steps = Vec::new();
        if let Some(open) = &mut self.open {
            let end = open.held.take().unwrap_or_else(|| {
                if self.stopping.as_ref() == Some(&open.id) {
                    End::Stopped { by_person: true }
                } else {
                    End::Failed(Failure::gone())
                }
            });
            self.end(end, &mut steps);
        }
        self.stopping = None;
        let left = self.waiting.drain(..).chain(self.early.drain(..));
        steps.extend(left.map(Step::Unread));
        steps
    }

    fn begin(&mut self, id: Id, steps: &mut Vec<Step>) {
        let (answers, unread) = match &id {
            Id::Message(uuid) => (vec![uuid.clone()], std::mem::take(&mut self.early)),
            Id::Own(_) => (Vec::new(), Vec::new()),
        };
        steps.push(Step::Began(id.clone()));
        self.open = Some(Open {
            id,
            answers,
            unread,
            held: None,
            error: None,
        });
    }

    fn begin_own(&mut self, steps: &mut Vec<Step>) {
        self.own += 1;
        self.begin(Id::Own(self.own), steps);
    }

    /// Somebody speaks and no turn runs. A message that waits is only answered
    /// once Claude Code says it began, where it says so.
    fn begin_if_none(&mut self, steps: &mut Vec<Step>) {
        if self.open.is_some() {
            return;
        }
        if self.names || self.waiting.is_empty() {
            self.begin_own(steps);
        } else {
            let uuid = self.waiting.remove(0);
            self.begin(Id::Message(uuid), steps);
        }
    }

    fn started(&mut self, uuid: &str, steps: &mut Vec<Step>) {
        if take(&mut self.waiting, uuid) {
            match &mut self.open {
                // Two sent close together run as one turn.
                Some(open) if matches!(open.id, Id::Message(_)) => {
                    open.answers.push(uuid.into());
                    steps.push(Step::Read(uuid.into()));
                }
                // Claude took it up in the middle of a turn of its own: from
                // here on it is the person's.
                Some(open) => {
                    self.early.append(&mut open.unread);
                    self.end(End::Done, steps);
                    self.begin(Id::Message(uuid.into()), steps);
                }
                None => self.begin(Id::Message(uuid.into()), steps),
            }
            return;
        }
        if let Some(open) = &mut self.open
            && take(&mut open.unread, uuid)
        {
            open.answers.push(uuid.into());
            open.held = None;
            steps.push(Step::Read(uuid.into()));
        }
    }

    fn dropped(&mut self, uuid: &str, steps: &mut Vec<Step>) {
        if take(&mut self.waiting, uuid) || take(&mut self.early, uuid) {
            steps.push(Step::Unread(uuid.into()));
            // Stopped before it began: the next one is not.
            if matches!(&self.stopping, Some(Id::Message(id)) if id == uuid) {
                self.stopping = None;
            }
            return;
        }
        let Some(open) = &mut self.open else {
            return;
        };
        if !take(&mut open.unread, uuid) {
            return;
        }
        steps.push(Step::Unread(uuid.into()));
        if open.unread.is_empty()
            && let Some(end) = open.held.take()
        {
            self.end(end, steps);
        }
    }

    fn result(&mut self, message: &Value, named: &[String], steps: &mut Vec<Step>) {
        let origin = message["origin"]["kind"].as_str();
        let own = origin.is_some_and(|kind| kind != "human");
        if self.open.is_none() {
            let empty = message["num_turns"].as_u64() == Some(0)
                || message["result"].as_str().is_some_and(str::is_empty);
            let failed = failure(message, None, self.at_limit).is_some();
            if !own && failed && !self.waiting.is_empty() {
                // The whole session failed, and names nobody for it.
                let uuid = self.waiting.remove(0);
                self.begin(Id::Message(uuid), steps);
            } else if own && empty && !failed {
                return;
            } else {
                self.begin_if_none(steps);
            }
        }
        let Some(open) = &mut self.open else {
            return;
        };
        let of_this = match (&open.id, named) {
            (Id::Own(_), _) => true,
            (Id::Message(_), []) => !own,
            (Id::Message(_), named) => named.iter().any(|uuid| open.answers.contains(uuid)),
        };
        if !of_this {
            return;
        }
        steps.push(Step::Said(open.id.clone()));
        if !self.names {
            // Nobody will say it: what was sent before this is taken as read.
            for uuid in open.unread.drain(..) {
                steps.push(Step::Read(uuid.clone()));
                open.answers.push(uuid);
            }
        }
        let reason = message["terminal_reason"].as_str().unwrap_or_default();
        let aborted = reason.starts_with("aborted");
        let stopping = self.stopping.as_ref() == Some(&open.id);
        let stopped = stopping || self.cut;
        if aborted && !stopped && open.answers.len() + open.unread.len() > 1 {
            // Cut short for a message sent into it, and it goes on with that.
            return;
        }
        let end = if aborted || stopping {
            End::Stopped {
                by_person: stopping,
            }
        } else {
            match failure(message, open.error.as_deref(), self.at_limit) {
                Some(failure) => End::Failed(failure),
                None => End::Done,
            }
        };
        // Claude Code has it and reads it next, after a failure too, and after
        // a card: only a Stop gives it back.
        let given_back = matches!(end, End::Stopped { .. }) && (stopping || !self.cut);
        if !open.unread.is_empty() && !given_back {
            self.cut = false;
            open.held = Some(end);
            return;
        }
        self.end(end, steps);
    }

    fn end(&mut self, end: End, steps: &mut Vec<Step>) {
        let Some(open) = self.open.take() else {
            return;
        };
        if self.stopping.as_ref() == Some(&open.id) {
            self.stopping = None;
        }
        self.cut = false;
        steps.extend(open.unread.into_iter().map(Step::Unread));
        steps.push(Step::Ended(open.id, end));
    }
}

/// The messages a reply names, in the order they were read.
fn named(message: &Value) -> Vec<String> {
    let text = |value: &Value| value.as_str().map(str::to_string);
    match message["user_message_uuids"].as_array() {
        Some(all) => all.iter().filter_map(text).collect(),
        None => text(&message["user_message_uuid"]).into_iter().collect(),
    }
}

/// Takes `uuid` out; whether it was there.
fn take(from: &mut Vec<String>, uuid: &str) -> bool {
    let at = from.iter().position(|own| own == uuid);
    at.map(|at| from.remove(at)).is_some()
}

#[cfg(test)]
#[path = "turns_tests.rs"]
mod tests;
