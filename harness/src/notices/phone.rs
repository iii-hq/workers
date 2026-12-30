//! The way to the phone: a function somebody else offers
//! (`notices.phone_function`), which writes the words and the link itself.
//!
//! [`Line`] is what the phone is to be told of one notice, and what it was told
//! last. No clock and no engine in it. Only the harness tries again, and only
//! what was surely not done: an answer that got lost may have rung.

use std::collections::BTreeMap;

use iii_sdk::errors::Error;
use iii_sdk::protocol::CallRequest;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::decide::{Action, DAY_MS, State};
use super::open::Open;
use super::route::Way;
use super::{Kind, PhoneChoice};
use crate::deps::Deps;
use crate::needs_you::ItemKind;

/// How long the phone function has to answer.
pub(crate) const ANSWER_MS: u64 = 15_000;
/// Between two tries of what was refused, for the first [`EAGER_MS`]; after
/// that each pause is twice the last, up to [`LONGEST_PAUSE_MS`].
const PAUSE_MS: i64 = 20_000;
const EAGER_MS: i64 = 120_000;
const LONGEST_PAUSE_MS: i64 = 600_000;
/// How long "done" is worth sending. Everything else, a take-back too, is for a
/// day.
const DONE_WORTH_MS: i64 = 600_000;

/// What the person wants of the phone, and whether there is one, at the moment
/// something happens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PhoneRules {
    /// `Off` too when no function is configured.
    pub wants: PhoneChoice,
    /// The catalogue has the function.
    pub there: bool,
    /// Quiet hours: only what needs the person comes through.
    pub quiet: bool,
}

impl PhoneRules {
    pub(crate) fn takes(&self, kind: Kind) -> bool {
        match self.wants {
            PhoneChoice::Off => false,
            PhoneChoice::NeedsYou => kind.needs_person(),
            PhoneChoice::All => kind.needs_person() || !self.quiet,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Op {
    Send,
    TakeBack,
}

/// What the phone function answered: `{ result }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Answer {
    Sent,
    /// Surely not done: tried again with the same id and revision.
    Refused,
    /// Nobody can say. A send may have rung: never again for that revision. A
    /// take-back rings nothing, and is tried again.
    Unknown,
}

/// What waits behind a `needs-you` notice, for the phone function to tell
/// whether another way has rung for it: the index's own id, kind and time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Behind {
    /// Only to compare. A provider's own call id is part of it, and that may
    /// name a function: whoever gets it neither shows nor logs it.
    pub id: String,
    pub kind: ItemKind,
    /// The index's `since_ms`, unchanged.
    pub raised_at: i64,
}

/// One call of the phone function. Nothing else ever goes there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Call {
    pub op: Op,
    pub id: String,
    pub revision: u64,
    pub kind: Kind,
    pub session_id: String,
    /// How many conversations a bundle stands for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    /// Only of a `needs-you` that is sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<Behind>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Want {
    Nothing,
    Send,
    TakeBack,
}

/// Where one notice stands with the phone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Line {
    pub kind: Kind,
    pub session_id: String,
    want: Want,
    /// Of what is wanted.
    revision: u64,
    due: i64,
    /// Not worth it after this.
    until: i64,
    /// When this was first tried, and the pause before the next try.
    since: Option<i64>,
    pause: i64,
    /// The call on its way. On disk before the call is made.
    busy: Option<(Op, u64)>,
    /// The turns that are done which it tells of, and when they ended.
    carried: BTreeMap<String, i64>,
    /// The phone may show it: something was sent, or may have been.
    there: bool,
    /// What is wanted now was refused or its answer got lost: the consoles do
    /// what the phone should have done.
    pub failed: bool,
}

impl Line {
    pub(crate) fn new(kind: Kind, session_id: &str) -> Self {
        Self {
            kind,
            session_id: session_id.to_owned(),
            want: Want::Nothing,
            revision: 0,
            due: 0,
            until: 0,
            since: None,
            pause: PAUSE_MS,
            busy: None,
            carried: BTreeMap::new(),
            there: false,
            failed: false,
        }
    }

    fn want(&mut self, want: Want, revision: u64, now: i64, until: i64) {
        self.want = want;
        self.revision = revision;
        self.due = now;
        self.until = until;
        self.since = None;
        self.pause = PAUSE_MS;
        self.failed = false;
    }

    pub(crate) fn send(
        &mut self,
        kind: Kind,
        session_id: &str,
        revision: u64,
        now: i64,
        until: i64,
    ) {
        self.kind = kind;
        self.session_id = session_id.to_owned();
        self.want(Want::Send, revision, now, until);
    }

    /// Settled: what the phone may show has to go, also what is on its way.
    pub(crate) fn take_back(&mut self, revision: u64, now: i64) {
        self.want(Want::TakeBack, revision, now, now + DAY_MS);
    }

    /// The person has seen it: what was not sent yet isn't needed any more.
    pub(crate) fn not_needed(&mut self) {
        if self.want == Want::Send {
            self.want = Want::Nothing;
        }
    }

    pub(crate) fn wants_to_send(&self) -> bool {
        self.want == Want::Send
    }

    pub(crate) fn is_sending(&self) -> bool {
        matches!(self.busy, Some((Op::Send, _)))
    }

    /// The next try waits until then, at least.
    pub(crate) fn not_before(&mut self, at: i64) {
        self.due = self.due.max(at);
    }

    /// The next call, if one is due: it is on its way from here on.
    pub(crate) fn next(&mut self, now: i64, rules: &PhoneRules) -> Option<(Op, u64)> {
        if self.busy.is_some() || self.want == Want::Nothing || self.due > now {
            return None;
        }
        let op = match self.want {
            Want::TakeBack => Op::TakeBack,
            _ => Op::Send,
        };
        if op == Op::TakeBack && now >= self.until {
            // Given up: nothing is left to do for it.
            self.there = false;
        }
        let nothing_to_take = op == Op::TakeBack && !self.there;
        let unwanted = op == Op::Send && !rules.takes(self.kind);
        if nothing_to_take || unwanted || now >= self.until {
            // A send that is given up was not made: the phone does not have it.
            self.failed |= op == Op::Send;
            self.want = Want::Nothing;
            return None;
        }
        if !rules.there {
            // The same as a call that finds no function.
            self.refused(now);
            return None;
        }
        self.since.get_or_insert(now);
        self.busy = Some((op, self.revision));
        self.busy
    }

    /// `true` when `answer` is that of the call on its way.
    pub(crate) fn answered(&mut self, call: (Op, u64), answer: Answer, now: i64) -> bool {
        if self.busy != Some(call) {
            return false;
        }
        self.busy = None;
        let (op, revision) = call;
        let answer = match (op, answer) {
            (Op::TakeBack, Answer::Unknown) => Answer::Refused,
            (_, answer) => answer,
        };
        if op == Op::Send && answer != Answer::Refused {
            self.there = true;
        }
        // Something newer is wanted meanwhile: it goes next.
        if revision != self.revision || self.want == Want::Nothing {
            return true;
        }
        self.failed = answer != Answer::Sent;
        if answer == Answer::Refused {
            self.refused(now);
        } else {
            self.want = Want::Nothing;
            self.there = op == Op::Send;
        }
        true
    }

    fn refused(&mut self, now: i64) {
        self.failed = true;
        let since = *self.since.get_or_insert(now);
        if now - since >= EAGER_MS {
            self.pause = (self.pause * 2).min(LONGEST_PAUSE_MS);
        }
        self.due = now + self.pause;
    }

    /// The clock was set back by `by`.
    pub(crate) fn set_back(&mut self, by: i64) {
        self.due -= by;
        self.until -= by;
        self.since = self.since.map(|at| at - by);
        for end in self.carried.values_mut() {
            *end -= by;
        }
    }

    /// The call a restart cut off.
    pub(crate) fn on_its_way(&self) -> Option<(Op, u64)> {
        self.busy
    }

    pub(crate) fn due_at(&self) -> Option<i64> {
        (self.busy.is_none() && self.want != Want::Nothing).then_some(self.due)
    }

    /// Nothing is wanted, on its way, or on the phone.
    pub(crate) fn is_over(&self) -> bool {
        self.busy.is_none() && self.want == Want::Nothing && !self.there
    }
}

/// How long a notice is worth sending: what is done for a while from when it could
/// first be told, everything else for a day.
pub(super) fn worth_until(open: &Open) -> i64 {
    match open.notice.kind {
        Kind::Done => open.told_at + DONE_WORTH_MS,
        _ => open.notice.at_ms + DAY_MS,
    }
}

/// The phone's side of the notices.
impl State {
    /// It was asked for this revision, and it is not sure to have it.
    pub(super) fn phone_failed(&self, open: &Open) -> bool {
        open.phoned
            && self
                .phone
                .get(&open.notice.id)
                .is_none_or(|line| line.failed)
    }

    pub(super) fn tell_phone(&mut self, open: usize, now: i64) {
        let open = &mut self.open[open];
        open.phoned = true;
        open.phone_at = None;
        let until = worth_until(open);
        let notice = &open.notice;
        self.phone
            .entry(notice.id.clone())
            .or_insert_with(|| Line::new(notice.kind, &notice.session_id))
            .send(notice.kind, &notice.session_id, notice.revision, now, until);
    }

    /// Make the calls to the phone that are due, each with what is so now.
    pub(super) fn call_phone(&mut self, now: i64, actions: &mut Vec<Action>) {
        let ids: Vec<String> = self.phone.keys().cloned().collect();
        for id in ids {
            let rules = self.rules;
            let Some(line) = self.phone.get_mut(&id) else {
                continue;
            };
            let Some((op, revision)) = line.next(now, &rules) else {
                continue;
            };
            let (kind, session_id) = (line.kind, line.session_id.clone());
            let mut open = self.open.iter();
            let open = open.find(|open| op == Op::Send && open.notice.id == id);
            line.carried = open.map(|open| open.ends.clone()).unwrap_or_default();
            let notice = open.map(|open| &open.notice);
            let count = notice.map(|notice| notice.members().len());
            let items = notice
                .filter(|notice| notice.kind == Kind::NeedsYou)
                .and_then(|notice| self.waits_in(&notice.session_id))
                .map(|items| {
                    let behind = items.iter().map(|(id, waiting)| Behind {
                        id: id.clone(),
                        kind: waiting.kind,
                        raised_at: waiting.raised_at,
                    });
                    behind.collect()
                });
            actions.push(Action::Phone(Call {
                op,
                id,
                revision,
                kind,
                session_id,
                count: count.filter(|count| *count > 1),
                items,
            }));
        }
    }

    /// The phone told of these turns, also when the notice has other news by now.
    fn phone_rang(&mut self, id: &str, turns: BTreeMap<String, i64>) {
        let Some(at) = self.open.iter().position(|open| open.notice.id == id) else {
            return;
        };
        let open = &mut self.open[at];
        for (chat, end) in turns {
            if open.ends.get(&chat) == Some(&end) {
                open.heard.insert(chat);
            }
        }
        self.no_news_left(at);
    }

    pub(super) fn phone_said(
        &mut self,
        id: &str,
        call: (Op, u64),
        answer: Answer,
        now: i64,
        actions: &mut Vec<Action>,
    ) {
        let Some(line) = self.phone.get_mut(id) else {
            return;
        };
        // The consoles were told when it failed first.
        let known = line.failed;
        if !line.answered(call, answer, now) {
            return;
        }
        let carried = std::mem::take(&mut line.carried);
        if answer == Answer::Sent {
            return self.phone_rang(id, carried);
        }
        let of_this = |open: &Open| open.notice.id == id && open.phoned && !open.noticed;
        let Some(open) = self.open.iter().position(of_this) else {
            return;
        };
        if !self.phone_failed(&self.open[open]) {
            return;
        }
        let needs = self.open[open].notice.kind.needs_person();
        if self.open[open].rang {
            if needs && !known {
                self.show_everywhere(open, actions);
            }
            return;
        }
        // What needs the person must not end in silence with a console open. A
        // device that came while the phone was asked was not told of anything.
        let there = match self.way(open, now) {
            Way::Device(device) => needs || self.is_in_use(&device, now),
            _ => needs && !known,
        };
        if there {
            self.ring(open, now, actions);
        }
    }
}

/// What came back of a call, read strictly: only a function that isn't there
/// and a clear `refused` were surely not done.
pub(crate) fn read_answer(result: Result<Value, Error>) -> Answer {
    match result {
        Ok(value) => serde_json::from_value(value["result"].clone()).unwrap_or(Answer::Unknown),
        Err(Error::Remote { code, .. }) if code == "function_not_found" => Answer::Refused,
        Err(_) => Answer::Unknown,
    }
}

/// Call the configured phone function once.
pub(crate) async fn call(deps: &Deps, call: &Call) -> Answer {
    let Some(function_id) = deps.cfg().await.notices.phone_function.clone() else {
        return Answer::Refused;
    };
    let answer = deps
        .iii
        .call(CallRequest {
            function_id,
            payload: serde_json::to_value(call).unwrap_or(Value::Null),
            action: None,
            timeout_ms: Some(ANSWER_MS),
        })
        .await;
    let answer = read_answer(answer);
    // Never what the function said besides: that may hold words of the chat.
    if answer == Answer::Sent {
        tracing::debug!(id = %call.id, revision = call.revision, op = ?call.op, "notices: the phone has it");
    } else {
        tracing::info!(id = %call.id, revision = call.revision, op = ?call.op, ?answer, "notices: the phone may not have it");
    }
    answer
}
