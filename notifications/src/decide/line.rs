//! What goes to the person's way: a function of another worker that reaches
//! them away from every console, and that they switched on.
//!
//! A [`Line`] is what the way is to be told of one notification. It is on disk
//! before the call is made. What was surely not done is tried again; a send
//! whose answer was lost may have rung, so it never is. A take-back rings
//! nothing, and is.
//!
//! These are the rules of the harness's notices for a phone (#2947).

use serde::{Deserialize, Serialize};

use super::route::THERE_MS;
use super::{Action, DAY_MS, REACTION_MS, State};
use crate::wire::Urgency;

/// Between two tries, for the first time; each later one is twice the last.
const PAUSE_MS: i64 = 20_000;
const LONGEST_PAUSE_MS: i64 = 600_000;
/// For how long a send that is refused is tried. After that a device rings.
const EAGER_MS: i64 = 120_000;
/// What is over and not taken back yet, at most: a way may never manage it.
pub const MOST_LINES: usize = 200;

/// What holds for ways at the moment of a step.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rules {
    /// The function of the way that is on.
    pub way: Option<String>,
    /// It is a quiet hour.
    pub quiet: bool,
    /// The topics the person lets through then.
    pub but: Vec<String>,
}

impl Rules {
    pub fn lets_through(&self, topic: Option<&str>) -> bool {
        !self.quiet || topic.is_some_and(|topic| self.but.iter().any(|but| but == topic))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Op {
    Send,
    TakeBack,
}

/// What became of a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reached {
    Sent,
    /// Surely not done.
    Refused,
    /// Nobody can say.
    Unknown,
    /// The way is off or gone, or a quiet hour began, so nobody was called.
    NoWay,
    /// What it is about was switched off in the meantime. Nobody was called.
    Off,
}

/// One call of the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToWay {
    pub way: String,
    pub op: Op,
    pub id: String,
    pub revision: u64,
    /// Of a send; the rest is only there to decide about it.
    pub title: Option<String>,
    pub urgent: bool,
    /// In iii's words what it is about; `None`: somebody sent it.
    pub own_topic: Option<String>,
    pub topic: Option<String>,
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Line {
    way: String,
    want: Option<Op>,
    /// Of what is wanted.
    revision: u64,
    due: i64,
    /// Not worth a try after this.
    until: i64,
    pause: i64,
    /// The call on its way.
    busy: Option<(Op, u64)>,
    /// The way may show it.
    there: bool,
    own_topic: Option<String>,
    /// Whether it may be told of is decided by these, also once it is closed.
    topic: Option<String>,
    session_id: Option<String>,
}

impl Line {
    fn want(&mut self, op: Op, revision: u64, now: i64, until: i64) {
        self.want = Some(op);
        self.revision = revision;
        self.due = now;
        self.until = until;
        self.pause = PAUSE_MS;
    }

    fn wants(&self, op: Op) -> bool {
        self.want == Some(op)
    }

    fn again_later(&mut self, now: i64) {
        self.due = now + self.pause;
        self.pause = (self.pause * 2).min(LONGEST_PAUSE_MS);
    }

    pub(super) fn due(&self) -> Option<i64> {
        (self.busy.is_none() && self.want.is_some()).then_some(self.due)
    }

    pub(super) fn set_back(&mut self, by: i64) {
        self.due -= by;
        self.until -= by;
    }
}

impl State {
    /// Nobody is at a device: whether the way takes it from here.
    pub(super) fn goes_to_way(&mut self, at: usize, now: i64) -> bool {
        if !self.may_go_to_way(at) {
            return false;
        }
        let known_at = self.began + THERE_MS;
        if now < known_at {
            // After a start devices need a while to say that they are there.
            self.open[at].way_due = Some(known_at);
        } else {
            self.send_to_way(at, now);
        }
        true
    }

    /// It is on, and was not told of this yet.
    fn may_go_to_way(&self, at: usize) -> bool {
        let open = &self.open[at];
        let it = &open.notification;
        self.rules.way.is_some()
            && it.urgency != Urgency::Low
            && open.told_way != Some(it.news)
            && self.rules.lets_through(it.topic.as_deref())
    }

    fn send_to_way(&mut self, at: usize, now: i64) {
        let Some(way) = self.rules.way.clone() else {
            return;
        };
        self.count_sound(at, now);
        let open = &mut self.open[at];
        open.way_due = None;
        let it = &open.notification;
        open.told_way = Some(it.news);
        let line = self.lines.entry(it.id.clone()).or_insert_with(|| Line {
            way: way.clone(),
            want: None,
            revision: 0,
            due: 0,
            until: 0,
            pause: PAUSE_MS,
            busy: None,
            there: false,
            own_topic: None,
            topic: None,
            session_id: None,
        });
        line.way = way;
        line.own_topic = it.topic.clone().filter(|_| it.stands_in_the_chat());
        line.topic = it.topic.clone();
        line.session_id = it.session_id.clone();
        line.want(Op::Send, it.revision, now, now + EAGER_MS);
    }

    /// A device rings for an urgent one: without a reaction the way is next.
    pub(super) fn way_is_next(&mut self, at: usize, now: i64) {
        if self.open[at].notification.urgency == Urgency::Urgent && self.may_go_to_way(at) {
            self.open[at].way_due = Some(now + REACTION_MS);
        }
    }

    /// The person knows, or a device rings: what was not sent yet need not be.
    pub(super) fn way_is_not_needed(&mut self, at: usize) {
        self.open[at].way_due = None;
        let id = &self.open[at].notification.id;
        if let Some(line) = self.lines.get_mut(id)
            && line.wants(Op::Send)
        {
            line.want = None;
        }
    }

    /// The call of the way is being made, or its answer awaited.
    pub(super) fn is_on_its_way(&self, at: usize) -> bool {
        let line = self.lines.get(&self.open[at].notification.id);
        line.is_some_and(|line| matches!(line.busy, Some((Op::Send, _))))
    }

    /// It is closed: what the way may show has to go.
    pub(super) fn take_back_from_way(&mut self, id: &str, revision: u64, now: i64) {
        let Some(line) = self.lines.get_mut(id) else {
            return;
        };
        if line.there || line.busy.is_some() {
            line.want(Op::TakeBack, revision, now, now + DAY_MS);
        } else {
            self.lines.remove(id);
        }
        while self.lines.len() > MOST_LINES {
            let over = self.lines.iter().filter(|(_, it)| it.wants(Op::TakeBack));
            let oldest = over.min_by_key(|(_, it)| it.until);
            let Some(oldest) = oldest.map(|(id, _)| id.clone()) else {
                break;
            };
            self.lines.remove(&oldest);
        }
    }

    /// What is about a chat that was off is no business of the way any more.
    pub(super) fn drop_lines_of(&mut self, session_id: &str) {
        let of = |line: &Line| line.session_id.as_deref() == Some(session_id);
        self.lines.retain(|_, line| !of(line));
    }

    pub(super) fn way_answered(
        &mut self,
        id: &str,
        call: (Op, u64),
        reached: Reached,
        now: i64,
        actions: &mut Vec<Action>,
    ) {
        let Some(line) = self
            .lines
            .get_mut(id)
            .filter(|line| line.busy == Some(call))
        else {
            return;
        };
        line.busy = None;
        // Something newer may be wanted by now.
        let is_wanted = line.want == Some(call.0) && line.revision == call.1;
        match (call.0, reached) {
            (Op::Send, Reached::NoWay) => {
                self.lines.remove(id);
                self.way_failed(id, now, actions);
            }
            (_, Reached::NoWay | Reached::Off) => {
                self.lines.remove(id);
            }
            (Op::Send, Reached::Sent | Reached::Unknown) => {
                line.there = true;
                if is_wanted {
                    line.want = None;
                }
                // It may have been sent again since, to ring once more.
                let its = |it: &&mut super::Open| {
                    it.notification.id == id && it.notification.news <= call.1
                };
                if let Some(open) = self.open.iter_mut().find(its) {
                    open.rang = true;
                }
            }
            (Op::Send, Reached::Refused) => {
                if is_wanted {
                    line.again_later(now);
                } else if line.wants(Op::TakeBack) && !line.there {
                    self.lines.remove(id);
                } else if line.want.is_none() {
                    self.way_failed(id, now, actions);
                }
            }
            (Op::TakeBack, Reached::Sent) => {
                line.there = false;
                if is_wanted {
                    self.lines.remove(id);
                }
            }
            (Op::TakeBack, _) => {
                if is_wanted {
                    line.again_later(now);
                }
            }
        }
    }

    /// The way did not take it: a device does what it should have done.
    fn way_failed(&mut self, id: &str, now: i64, actions: &mut Vec<Action>) {
        let its = |open: &super::Open| open.notification.id == id;
        let open = self.open.iter().position(its);
        if let Some(at) = open.filter(|at| !self.open[*at].rang && self.open[*at].asked.is_none()) {
            self.ring_last_used(at, now, actions);
        }
    }

    /// The calls that are due, and those that are given up.
    pub(super) fn ways_due(&mut self, now: i64, actions: &mut Vec<Action>) {
        for at in 0..self.open.len() {
            if self.open[at].way_due.is_some_and(|due| due <= now) {
                self.open[at].way_due = None;
                if self.may_go_to_way(at) && self.may_sound(at, now) {
                    self.send_to_way(at, now);
                } else if !self.open[at].rang && self.open[at].asked.is_none() {
                    self.ring_if_not_too_often(at, now, actions);
                }
            }
            // Somebody is there before the next try.
            let open = &self.open[at];
            let line = self.lines.get(&open.notification.id);
            let waits = line.is_some_and(|line| line.busy.is_none() && line.wants(Op::Send));
            if waits && !open.rang && open.asked.is_none() && self.is_one_in_use(at, now) {
                self.ring(at, now, actions);
            }
        }
        let ids: Vec<String> = self.lines.keys().cloned().collect();
        for id in ids {
            self.line_due(&id, now, actions);
        }
    }

    fn line_due(&mut self, id: &str, now: i64, actions: &mut Vec<Action>) {
        let line = &self.lines[id];
        if line.busy.is_some() {
            return;
        }
        if self.rules.way.as_ref() != Some(&line.way) {
            // Another way is on, or none: this one is called for nothing more.
            let was_to_send = line.wants(Op::Send);
            self.lines.remove(id);
            if was_to_send {
                self.way_failed(id, now, actions);
            }
            return;
        }
        let Some(op) = line.want.filter(|_| line.due <= now) else {
            return;
        };
        let held = op == Op::Send && !self.rules.lets_through(line.topic.as_deref());
        if held || now >= line.until {
            if op == Op::TakeBack || !line.there {
                self.lines.remove(id);
            } else if let Some(line) = self.lines.get_mut(id) {
                line.want = None;
            }
            if op == Op::Send {
                self.way_failed(id, now, actions);
            }
            return;
        }
        let open = self.open.iter().find(|open| open.notification.id == id);
        let it = open.map(|open| &open.notification);
        actions.push(Action::Way(ToWay {
            way: line.way.clone(),
            op,
            id: id.to_owned(),
            revision: line.revision,
            title: it.filter(|_| op == Op::Send).map(|it| it.title.clone()),
            urgent: it.is_some_and(|it| it.urgency == Urgency::Urgent),
            own_topic: line.own_topic.clone(),
            topic: line.topic.clone(),
            session_id: line.session_id.clone(),
        }));
        if let Some(line) = self.lines.get_mut(id) {
            line.busy = Some((op, line.revision));
        }
    }

    /// Of the calls that are written down as made, those that are not in
    /// `made` were not: the write was in doubt, so nothing was done after it.
    pub fn only_made(&mut self, made: impl Fn(&str, Op, u64) -> bool, now: i64) {
        for (id, line) in &mut self.lines {
            if line
                .busy
                .is_some_and(|(op, revision)| !made(id, op, revision))
            {
                line.busy = None;
                line.due = now;
            }
        }
    }

    /// The process that made the calls is gone, and with it their answers.
    pub(super) fn ways_restarted(&mut self, now: i64) {
        self.began = now;
        // Devices need a while to say that they are there, for this as well.
        let known_at = now + THERE_MS;
        for due in self
            .open
            .iter_mut()
            .filter_map(|open| open.way_due.as_mut())
        {
            *due = known_at.max(*due);
        }
        let sends = self.lines.values_mut().filter(|line| line.wants(Op::Send));
        for line in sends {
            line.due = known_at.max(line.due);
            line.until = line.until.max(line.due + EAGER_MS);
        }
        let lost: Vec<(String, Op, u64)> = self
            .lines
            .iter()
            .filter_map(|(id, line)| line.busy.map(|(op, revision)| (id.clone(), op, revision)))
            .collect();
        for (id, op, revision) in lost {
            self.way_answered(&id, (op, revision), Reached::Unknown, now, &mut Vec::new());
        }
    }
}

#[cfg(test)]
#[path = "line_tests.rs"]
mod tests;
