//! What is worth a notice, and what becomes of it: [`decide`]. No clock, no
//! engine and no store in it; whoever calls it says what happened and when.
//!
//! Here is what happened (an item waits, a turn ended, a schedule's run is over).
//! [`super::open`] is the notices that come of it, [`super::route`] who gets
//! told, and how it goes on from there.
//!
//! Everything that waits for a time is a time in the [`State`], and the state
//! is on disk, so a restart goes on in the middle of any wait. Only the devices
//! are forgotten with the process: after a restart nobody counts as there.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::loudness::Answers;
use super::open::Open;
use super::rest;
use super::{Kind, Notice, Shows};
use crate::needs_you::{ItemKind, Need};

/// Something that needs the person and is settled within this is no notice.
pub(crate) const PATIENCE_MS: i64 = 2_000;
/// Turns done within this are one notice.
pub(crate) const BUNDLE_MS: i64 = 4_000;
/// How long a schedule's conversation waits for `cron` to say how its run
/// ended. In doubt it is a finding.
pub(crate) const RUN_MS: i64 = 60_000;
/// A device used within this is in use.
pub(crate) const IN_USE_MS: i64 = 60_000;
/// A device not heard of for longer isn't there.
pub(crate) const THERE_MS: i64 = 90_000;
/// A touch counts as one after a notice only this much later: how long a
/// device's word takes to get here varies.
pub(crate) const MARGIN_MS: i64 = 1_000;
/// How long what was told, and what is over, is remembered.
pub(crate) const DAY_MS: i64 = 24 * 3_600_000;

/// Something that waits on the person, as far as a notice needs to know it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Waiting {
    pub kind: ItemKind,
    /// The Needs-you index's `since_ms`, unchanged.
    pub raised_at: i64,
    /// Which one it is, of what only the person can do.
    #[serde(default)]
    pub need: Need,
}

/// What waits in one conversation, by item id.
pub(crate) type Items = BTreeMap<String, Waiting>;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Event {
    /// All that waits in the conversation now, so one heard twice, late or out
    /// of order changes nothing.
    Waits {
        chat: String,
        items: Items,
    },
    /// A main conversation's turn ended for good; not one the person stopped.
    Ended {
        chat: String,
        kind: Kind,
        at: i64,
        /// Snoozed or archived: that it is done is no news then.
        aside: bool,
        /// The schedule whose run this may have been.
        schedule: Option<String>,
    },
    /// A turn began in the conversation.
    Started {
        chat: String,
        at: i64,
    },
    /// The person wrote in it.
    Wrote {
        chat: String,
        at: i64,
    },
    /// A schedule's run began, or ended.
    Run {
        schedule: String,
        run: Run,
    },
    /// The conversation was deleted.
    Deleted {
        chat: String,
    },
    Present(Presence),
    /// A console showed the notice.
    Shown {
        device: String,
        id: String,
        revision: u64,
    },
    /// The state was just read from disk: `waits` is what waits now, in every
    /// conversation the state or the index knows of. One event, so that nothing
    /// settled meanwhile is told of first.
    Restarted {
        waits: Vec<(String, Items)>,
    },
    /// The person or an agent switched something on or off, for whichever
    /// conversation.
    Switched,
    /// A time has come.
    Tick,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Run {
    Running,
    Over { quiet: bool },
}

/// What a console says of itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Presence {
    pub device: String,
    /// How long ago it was used last. Never a time of day: clocks differ.
    pub used_ago: Option<i64>,
    /// The conversations on screen in a window in front.
    pub chats: Vec<String>,
    pub shows: Shows,
    pub gone: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Action {
    /// `ring` makes the sound and shows it; `all`: every open console shows it.
    /// Neither: it changed, and nobody is told.
    Show {
        notice: Notice,
        ring: Option<String>,
        all: bool,
    },
    TakeBack {
        notice: Notice,
    },
}

#[derive(Debug, Clone, Default)]
pub(super) struct Device {
    pub used_at: Option<i64>,
    pub heard_at: i64,
    pub chats: Vec<String>,
    pub shows: Shows,
}

impl Device {
    pub fn in_use(&self, now: i64) -> bool {
        now - self.heard_at <= THERE_MS && self.used_at.is_some_and(|at| now - at <= IN_USE_MS)
    }

    pub fn used_since(&self, at: i64) -> bool {
        self.used_at.is_some_and(|used| used > at + MARGIN_MS)
    }
}

/// A turn that ended and is not told yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Ended {
    pub kind: Kind,
    pub at: i64,
    pub due: i64,
    /// It waits for this schedule's run to end, until `due` at most.
    pub schedule: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct State {
    /// The time of the last step, to notice a clock that was set back.
    pub(super) clock: i64,
    /// When this began without knowing what was told before: what waits since
    /// before that makes no sound, also when approval-gate names it later.
    pub(super) began: i64,
    /// Of the last change. Always rises, also when the state on disk was lost:
    /// at least the time in milliseconds.
    pub revision: u64,
    /// What waits, by main conversation.
    pub(super) waits: BTreeMap<String, Items>,
    /// The items a notice was made of, and when: they make none again.
    pub(super) told: BTreeMap<String, i64>,
    /// The same for what only the person can do, by main conversation ([`rest`]).
    pub(super) actions_told: BTreeMap<String, rest::Told>,
    /// The conversations with something new that waits, and until when a quick
    /// answer still spares the notice.
    pub(super) patience: BTreeMap<String, i64>,
    /// The conversations whose waiting makes no sound, because that is off. How a
    /// turn ends in them isn't held back for it.
    pub(super) hushed: BTreeSet<String>,
    pub(super) ended: BTreeMap<String, Ended>,
    pub(super) open: Vec<Open>,
    /// What this step knows of what is off ([`super::loudness`]).
    #[serde(skip)]
    pub(crate) answers: Answers,
    #[serde(skip)]
    pub(super) devices: BTreeMap<String, Device>,
    /// The last word on each schedule, and when it came.
    #[serde(skip)]
    runs: BTreeMap<String, (Run, i64)>,
    /// When each conversation's last turn began.
    #[serde(skip)]
    started: BTreeMap<String, i64>,
}

/// What `event` at `now` (epoch ms) makes of `state`, and what to do about it,
/// in this order. Whatever was due by then happens too.
pub(crate) fn decide(mut state: State, event: Event, now: i64) -> (State, Vec<Action>) {
    let mut actions = Vec::new();
    if now < state.clock {
        state.set_back(state.clock - now);
    }
    state.clock = now;
    state.hear(event, now, &mut actions);
    state.what_is_due(now, &mut actions);
    state.forget(now);
    (state, actions)
}

/// An item as `told` remembers it. An answer the agent did not take has the
/// card's id and is news each time.
pub(super) fn told_as(id: &str, waiting: &Waiting) -> String {
    match waiting.kind {
        ItemKind::RelayFailed => format!("{id}!{}", waiting.raised_at),
        _ => id.to_owned(),
    }
}

impl State {
    /// A first start, or a state that was lost: nobody can say what of `waits`
    /// was told, so none of it rings now ([`State::come_back`]).
    pub(crate) fn unknown_past<'a>(
        waits: impl Iterator<Item = (&'a String, &'a Items)>,
        now: i64,
    ) -> Self {
        let mut state = Self {
            began: now,
            ..Self::default()
        };
        for (chat, items) in waits {
            state.is_told(chat, items, now);
        }
        state
    }

    /// A notice was made of `items`, all that waits in `chat`.
    pub(super) fn is_told(&mut self, chat: &str, items: &Items, now: i64) {
        for (id, waiting) in items {
            match waiting.kind {
                ItemKind::Action => self.action_is_told(chat, items, now),
                _ => {
                    self.told.insert(told_as(id, waiting), now);
                }
            }
        }
    }

    /// The conversations something waits in, as far as this state knows.
    pub(crate) fn waiting_chats(&self) -> impl Iterator<Item = &String> {
        self.waits.keys()
    }

    pub(crate) fn waits_in(&self, chat: &str) -> Option<&Items> {
        self.waits.get(chat)
    }

    /// The notices consoles were told of, oldest first.
    pub(crate) fn notices(&self) -> Vec<Notice> {
        let mut notices: Vec<Notice> = self
            .open
            .iter()
            .filter(|open| open.out)
            .map(|open| open.notice.clone())
            .collect();
        notices.sort_by_key(|notice| notice.revision);
        notices
    }

    /// When something is due next.
    pub(crate) fn next_due(&self) -> Option<i64> {
        let of_open = self.open.iter().flat_map(|open| {
            [
                open.asked.as_ref().map(|asked| asked.until),
                open.look_at,
                open.old_at(),
            ]
        });
        self.patience
            .values()
            .copied()
            .chain(
                self.ended
                    .iter()
                    .filter(|(chat, _)| !self.is_held(chat))
                    .map(|(_, ended)| ended.due),
            )
            .chain(of_open.flatten())
            .chain(self.rests().map(|(_, until)| until))
            .min()
    }

    /// No notice was made of it yet.
    pub(super) fn is_new(&self, chat: &str, id: &str, waiting: &Waiting) -> bool {
        waiting.raised_at >= self.began
            && match waiting.kind {
                ItemKind::Action => !self.action_is_silent(chat),
                _ => !self.told.contains_key(&told_as(id, waiting)),
            }
    }

    /// Something waits in the conversation: that it needs the person is told
    /// already, and how its turn ended when that is settled.
    pub(super) fn is_held(&self, chat: &str) -> bool {
        self.waits.contains_key(chat) && !self.hushed.contains(chat)
    }

    /// Done, with nothing to wait for but the others.
    pub(super) fn is_ready(&self, chat: &str, ended: &Ended) -> bool {
        ended.kind == Kind::Done && ended.schedule.is_none() && !self.is_held(chat)
    }

    /// The clock was set back by `by`. What waits for a time waits no longer for
    /// that, and nobody can say any more when a device was used.
    fn set_back(&mut self, by: i64) {
        self.devices.clear();
        self.began -= by;
        let times = self.told.values_mut().chain(self.patience.values_mut());
        let times = times.chain(self.started.values_mut());
        let times = times.chain(self.runs.values_mut().map(|(_, at)| at));
        let times = times.chain(self.actions_told.values_mut().map(|told| &mut told.at));
        for at in times {
            *at -= by;
        }
        for ended in self.ended.values_mut() {
            ended.at -= by;
            ended.due -= by;
        }
        for open in &mut self.open {
            open.set_back(by);
        }
    }

    pub(super) fn bump(&mut self, now: i64) -> u64 {
        self.revision = (self.revision + 1).max(now.max(0) as u64);
        self.revision
    }

    fn hear(&mut self, event: Event, now: i64, actions: &mut Vec<Action>) {
        match event {
            Event::Waits { chat, items } => self.waits_now(chat, items, now, actions),
            Event::Ended {
                chat,
                kind,
                at,
                aside,
                schedule,
            } => {
                let followed = self.started.get(&chat).is_some_and(|began| *began > at);
                if !followed && !(aside && kind == Kind::Done) {
                    self.has_ended(chat, kind, at, schedule, now);
                }
            }
            Event::Started { chat, at } => {
                if self.ended.get(&chat).is_some_and(|ended| ended.at <= at) {
                    self.ended.remove(&chat);
                }
                self.started.insert(chat, at);
            }
            Event::Wrote { chat, at } => {
                if self.ended.get(&chat).is_some_and(|ended| ended.at <= at) {
                    self.ended.remove(&chat);
                }
                self.seen(&chat, at, now, actions);
            }
            Event::Run { schedule, run } => self.run(schedule, run, now),
            Event::Deleted { chat } => {
                self.waits_now(chat.clone(), Items::new(), now, actions);
                self.ended.remove(&chat);
                self.seen(&chat, i64::MAX, now, actions);
            }
            Event::Present(presence) => self.present(presence, now, actions),
            Event::Shown {
                device,
                id,
                revision,
            } => self.shown(device, &id, revision, now, actions),
            Event::Restarted { waits } => {
                for (chat, items) in waits {
                    self.waits_now(chat, items, now, actions);
                }
                self.restarted(now);
                // It may have been switched while nobody was here to hear of it.
                self.switched_all(now, actions);
            }
            Event::Switched => self.switched(now, actions),
            Event::Tick => {}
        }
    }

    /// Nobody heard of `items`, and their notice goes: should they come back,
    /// they are as new as they were.
    pub(super) fn is_unheard(&mut self, chat: &str, items: &Items) {
        for (id, waiting) in items {
            self.told.remove(&told_as(id, waiting));
        }
        self.action_was_unheard(chat);
    }

    pub(super) fn waits_now(
        &mut self,
        chat: String,
        items: Items,
        now: i64,
        actions: &mut Vec<Action>,
    ) {
        if items.is_empty() {
            let Some(before) = self.waits.remove(&chat) else {
                return;
            };
            self.patience.remove(&chat);
            self.hushed.remove(&chat);
            if let Some(at) = self.needs_you(&chat) {
                if self.nobody_heard(at) || self.is_owed(at) {
                    self.is_unheard(&chat, &before);
                }
                self.close(at, now, actions);
            }
            // How its turn ended was held until now. The answer may start
            // another one.
            if let Some(ended) = self.ended.get_mut(&chat) {
                let pause = match ended.kind {
                    Kind::Done => BUNDLE_MS,
                    _ => PATIENCE_MS,
                };
                ended.due = ended.due.max(now + pause);
            }
            return;
        }
        let before = self.waits.insert(chat.clone(), items.clone());
        let is_new = |(id, waiting): (&String, &Waiting)| self.is_new(&chat, id, waiting);
        let new = items.iter().any(is_new);
        // The one the patience began with may be settled by now.
        let still = before
            .iter()
            .flatten()
            .any(|(id, waiting)| items.get(id) == Some(waiting) && self.is_new(&chat, id, waiting));
        if !new {
            // Of a time nobody can say anything about, it counts as told.
            self.action_is_told(&chat, &items, now);
        }
        self.asks_anew(&chat, now, actions);
        if !new {
            self.patience.remove(&chat);
            if self.needs_you(&chat).is_some() {
                return;
            }
            if self.only_rests(&chat) {
                self.show_silently(&chat, now, actions);
            } else {
                self.come_back(chat, now, actions);
            }
        } else if !still || !self.patience.contains_key(&chat) {
            self.patience.insert(chat, now + PATIENCE_MS);
        }
    }

    fn has_ended(&mut self, chat: String, kind: Kind, at: i64, schedule: Option<String>, now: i64) {
        let mut ended = Ended {
            kind,
            at,
            due: now + PATIENCE_MS,
            schedule: None,
        };
        if kind == Kind::Done {
            ended.due = self.bundle_due(now);
            let last = schedule.as_ref().and_then(|id| self.runs.get(id)).copied();
            match last {
                // `cron` was faster than the word of the turn.
                Some((Run::Over { quiet: true }, said)) if said >= at => return,
                // Over before this turn was: no run is going on, somebody
                // talks with the agent.
                Some((Run::Over { .. }, _)) => {}
                _ if schedule.is_some() => {
                    ended.schedule = schedule;
                    ended.due = now + RUN_MS;
                }
                _ => {}
            }
        }
        self.ended.insert(chat, ended);
    }

    /// When the turns that are done now are told: with those already waiting.
    fn bundle_due(&self, now: i64) -> i64 {
        self.ended
            .iter()
            .filter(|(chat, ended)| self.is_ready(chat, ended))
            .map(|(_, ended)| ended.due)
            .min()
            .unwrap_or(now + BUNDLE_MS)
    }

    fn run(&mut self, schedule: String, run: Run, now: i64) {
        if let Run::Over { quiet } = run {
            let waiting: Vec<String> = self
                .ended
                .iter()
                .filter(|(_, ended)| ended.schedule.as_ref() == Some(&schedule))
                .map(|(chat, _)| chat.clone())
                .collect();
            // `cron` does not say which conversation it was. With more than one
            // of this schedule, neither is taken for the quiet one.
            if let [chat] = waiting.as_slice() {
                let due = self.bundle_due(now);
                if quiet {
                    self.ended.remove(chat);
                } else if let Some(ended) = self.ended.get_mut(chat) {
                    ended.schedule = None;
                    ended.due = due;
                }
            }
        }
        self.runs.insert(schedule, (run, now));
    }

    fn forget(&mut self, now: i64) {
        let fresh = |at: &i64| now - *at <= DAY_MS;
        let waiting: BTreeSet<String> = self
            .waits
            .values()
            .flatten()
            .map(|(id, waiting)| told_as(id, waiting))
            .collect();
        self.told
            .retain(|item, at| fresh(at) || waiting.contains(item));
        self.forget_actions();
        self.ended.retain(|_, ended| fresh(&ended.at));
        self.runs.retain(|_, (_, at)| fresh(at));
        self.started.retain(|_, at| fresh(at));
        self.devices.retain(|_, device| fresh(&device.heard_at));
    }
}
