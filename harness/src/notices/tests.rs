//! The cases of the notices, by their numbers, with invented times: what
//! [`decide`] does with devices and what happens. Times are
//! milliseconds since [`T0`].

use super::decide::{Action, Event, Items, Presence, Run, State, Waiting, decide};
use super::loudness::How;
use super::*;
use crate::needs_you::{ItemKind, Need};

mod asks;
mod news;
mod off;
mod rest;
mod restarts;
mod sequences;
mod silences;
mod what;
mod who;

const T0: i64 = 1_800_000_000_000;
const SECOND: i64 = 1_000;
const MINUTE: i64 = 60 * SECOND;
const HOUR: i64 = 60 * MINUTE;

/// A harness with a clock of its own: the state, and what it did.
struct World {
    state: State,
    now: i64,
    /// Which devices are awake: they say `shown` at once when they are asked
    /// to ring, and to whatever every console has to show.
    awake: Vec<&'static str>,
    /// What `notifications` says is off; of all else, that it is on.
    off: Vec<(&'static str, Kind, How)>,
    /// `notifications` is not there.
    alone: bool,
    /// About these it gives no answer.
    mute: Vec<(&'static str, Kind)>,
    log: Vec<(i64, Action)>,
}

fn world() -> World {
    World {
        state: State::default(),
        now: 0,
        awake: Vec::new(),
        off: Vec::new(),
        alone: false,
        mute: Vec::new(),
        log: Vec::new(),
    }
}

impl World {
    fn hear(&mut self, event: Event) -> &mut Self {
        let mut events = vec![event];
        let mut heard = 0;
        while let Some(event) = events.get(heard).cloned() {
            heard += 1;
            assert!(heard < 200, "answers without end: {:?}", self.log.last());
            let actions = self.step(event);
            for action in actions {
                events.extend(self.shown_by(&action));
                self.log.push((self.now, action));
            }
        }
        self
    }

    /// As [`super::step_locked`] does it, with [`Self::off`] for an answer.
    fn step(&mut self, event: Event) -> Vec<Action> {
        let mut answers = Answers::default();
        for _ in 0..10 {
            let mut state = self.state.clone();
            state.answers = answers;
            let (mut state, actions) = decide(state, event.clone(), T0 + self.now);
            answers = std::mem::take(&mut state.answers);
            if answers.missing().is_empty() {
                self.state = state;
                return actions;
            }
            let mut failed = false;
            for (chat, kind) in answers.missing().clone() {
                let off = self.off.iter().find(|(c, k, _)| *c == chat && *k == kind);
                let how = off.map_or(How::Loud, |(_, _, how)| *how);
                let mute = self.alone || self.mute.iter().any(|(c, k)| *c == chat && *k == kind);
                failed |= mute;
                answers.learn((chat, kind), (!mute).then_some(how));
            }
            if failed {
                answers.give_up();
            }
        }
        panic!("it asks without end: {event:?}");
    }

    /// Something was switched: `off` is what is off now.
    fn switch(&mut self, off: &[(&'static str, Kind, How)]) -> &mut Self {
        self.off = off.to_vec();
        self.hear(Event::Switched)
    }

    /// The clock is set back. The timer that runs notices it when it fires.
    fn set_back(&mut self, by: i64) -> &mut Self {
        self.hear(Event::Tick);
        self.now -= by;
        self.hear(Event::Tick)
    }

    fn shown_by(&self, action: &Action) -> Vec<Event> {
        let Action::Show { notice, ring, all } = action else {
            return Vec::new();
        };
        self.awake
            .iter()
            .filter(|device| *all || ring.as_deref() == Some(**device))
            .map(|device| Event::Shown {
                device: (*device).into(),
                id: notice.id.clone(),
                revision: notice.revision,
            })
            .collect()
    }

    /// Let time pass until `at`: every timer fires when it is due.
    fn at(&mut self, at: i64) -> &mut Self {
        for _ in 0..10_000 {
            match self.state.next_due() {
                Some(due) if due <= T0 + at => {
                    self.now = self.now.max(due - T0);
                    self.hear(Event::Tick);
                }
                _ => {
                    self.now = at;
                    return self;
                }
            }
        }
        panic!("a timer that never ends: {:?}", self.state);
    }

    fn waits(&mut self, chat: &str, ids: &[&str]) -> &mut Self {
        let items = items(ids);
        self.hear(Event::Waits {
            chat: chat.into(),
            items,
        })
    }

    fn ended(&mut self, chat: &str, kind: Kind) -> &mut Self {
        self.ended_as(chat, kind, false, None)
    }

    fn ended_as(
        &mut self,
        chat: &str,
        kind: Kind,
        aside: bool,
        schedule: Option<&str>,
    ) -> &mut Self {
        let at = T0 + self.now;
        self.hear(Event::Ended {
            chat: chat.into(),
            kind,
            at,
            aside,
            schedule: schedule.map(str::to_owned),
        })
    }

    fn started(&mut self, chat: &str) -> &mut Self {
        let at = T0 + self.now;
        self.hear(Event::Started {
            chat: chat.into(),
            at,
        })
    }

    fn run(&mut self, schedule: &str, run: Run) -> &mut Self {
        self.hear(Event::Run {
            schedule: schedule.into(),
            run,
        })
    }

    /// `device` says that it was used `ago`, with `chats` in front.
    fn present(&mut self, device: &str, ago: i64, chats: &[&str]) -> &mut Self {
        self.present_as(device, ago, chats, Shows::default())
    }

    fn present_as(&mut self, device: &str, ago: i64, chats: &[&str], shows: Shows) -> &mut Self {
        self.hear(Event::Present(Presence {
            device: device.into(),
            used_ago: Some(ago),
            chats: chats.iter().map(|chat| (*chat).to_owned()).collect(),
            shows,
            gone: false,
        }))
    }

    fn gone(&mut self, device: &str) -> &mut Self {
        self.hear(Event::Present(Presence {
            device: device.into(),
            gone: true,
            ..Presence::default()
        }))
    }

    /// The process ends and another one begins: what is on disk is left.
    /// The same waits as before.
    fn restart(&mut self) -> &mut Self {
        let waits = self.state.waits.clone().into_iter().collect();
        self.restart_with(waits)
    }

    fn restart_with(&mut self, waits: Vec<(String, Items)>) -> &mut Self {
        self.state = serde_json::from_value(serde_json::to_value(&self.state).unwrap()).unwrap();
        self.hear(Event::Restarted { waits })
    }

    /// Who made a sound, when, and for what.
    fn rings(&self) -> Vec<(i64, &str, Kind)> {
        self.log
            .iter()
            .filter_map(|(at, action)| match action {
                Action::Show {
                    notice,
                    ring: Some(device),
                    ..
                } => Some((*at, device.as_str(), notice.kind)),
                _ => None,
            })
            .collect()
    }

    fn taken_back(&self) -> usize {
        self.log
            .iter()
            .filter(|(_, action)| matches!(action, Action::TakeBack { .. }))
            .count()
    }

    fn last_shown(&self) -> (&Notice, Option<&str>, bool) {
        self.log
            .iter()
            .rev()
            .find_map(|(_, action)| match action {
                Action::Show { notice, ring, all } => Some((notice, ring.as_deref(), *all)),
                _ => None,
            })
            .expect("a notice was shown")
    }

    fn is_silent(&self) -> bool {
        self.log.is_empty()
    }
}

/// Something that waits since `raised_at`, and is what it is since then.
fn one(kind: ItemKind, raised_at: i64) -> Waiting {
    Waiting {
        kind,
        raised_at,
        need: Need::new(raised_at),
    }
}

fn items(ids: &[&str]) -> Items {
    ids.iter()
        .map(|id| {
            let waiting = one(ItemKind::Question, 123_456_789);
            ((*id).to_owned(), waiting)
        })
        .collect()
}

const SILENT: Shows = Shows {
    sound: false,
    system: false,
    only_needs_you: false,
};
