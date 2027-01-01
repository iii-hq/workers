//! What becomes of a notification: [`decide`]. No clock, no engine and no
//! store in it; whoever calls it says what happened and when.
//!
//! One device rings: the one in use, else the one used last. It has to say that
//! it showed the notification, or the next one is asked. What nobody could be
//! told rings on the first device that is there again. What is closed on one
//! goes from all.
//!
//! Everything that waits for a time is a time in the [`State`], and the state is
//! on disk, so a restart goes on in the middle of any wait. Only the devices are
//! forgotten with the process: after a restart nobody counts as there until they
//! say so.
//!
//! With nobody at a device it goes to the person's way, if one is on ([`line`]).
//!
//! The rules for the devices are those of the harness's notices (#2946).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::wire::{Notification, Shows, Urgency};

mod line;
mod route;

use line::Line;
pub use line::{MOST_LINES, Op, Reached, Rules, ToWay};
use route::Device;

/// How long a console has to say that it showed one.
pub const SHOWN_MS: i64 = 10_000;
/// How often one device is asked for the same thing without ever saying that it
/// showed it: one that never says so must not ring for ever.
pub const MOST_ASKS: u32 = 3;
/// One about the chat on screen waits this long for the person to react there.
pub const REACTION_MS: i64 = 120_000;
/// How long what is over is remembered, and one that is not urgent is kept.
pub const DAY_MS: i64 = 24 * 3_600_000;
/// Sounds in [`SPAN_MS`], of one chat's agents, of all other callers together,
/// and of everybody; after them one each [`APART_MS`]. Not by topic: whoever
/// sends makes those up.
pub const MOST_OF_CHAT: usize = 5;
pub const MOST_OF_OTHERS: usize = 10;
pub const MOST_OF_ALL: usize = 20;
pub const SPAN_MS: i64 = 600_000;
pub const APART_MS: i64 = 120_000;
/// Open ones at most. The oldest that is not urgent goes first.
pub const MOST_OPEN: usize = 100;
/// Urgent ones at most of callers that are no agent, all together.
pub const MOST_URGENT: usize = 20;
/// Of how many that are over it is remembered.
pub const MOST_OVER: usize = 1_000;

/// What is asked for, its words already as they are shown.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sending {
    /// The sender and its name for it: nobody reaches another's.
    pub key: String,
    pub sender: String,
    /// The sender gave it a name, so it can send the same one again.
    pub named: bool,
    /// The id it gets if it is new.
    pub id: String,
    /// iii made the call for an agent of `session_id`.
    pub by_agent: bool,
    pub title: String,
    pub text: Option<String>,
    pub session_id: Option<String>,
    pub topic: Option<String>,
    pub urgency: Urgency,
    pub link: Option<String>,
    /// Ring, although it is there with the same words.
    pub again: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Send(Sending),
    /// By the sender's name for it (`key`), or by the id it has here.
    Withdraw {
        key: String,
        sender: String,
        id: String,
    },
    /// The chat was deleted, and what is open about it goes.
    ChatGone {
        session_id: String,
        /// It was off, so the way hears no more of it.
        off: bool,
    },
    /// The person closed it on a device.
    Close {
        id: String,
    },
    Present(Presence),
    /// A device showed this revision.
    Shown {
        device: String,
        id: String,
        revision: u64,
    },
    /// What became of a [`ToWay`].
    Way {
        id: String,
        op: Op,
        revision: u64,
        reached: Reached,
    },
    /// The worker started again.
    Restarted,
    /// A time has come.
    Tick,
}

/// What a console says of itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Presence {
    pub device: String,
    /// How long ago it was used last. Never a time of day: clocks differ.
    pub used_ago: Option<i64>,
    /// The chats on screen in a window in front.
    pub chats: Vec<String>,
    pub shows: Shows,
    pub gone: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// `ring` shows it and makes the sound; `all`: every open console shows it.
    Show {
        notification: Notification,
        ring: Option<String>,
        all: bool,
    },
    TakeBack {
        id: String,
        revision: u64,
    },
    Way(ToWay),
}

/// What a sender is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// A device was asked to show it, or has shown it.
    Told,
    /// Nobody is there: it rings when somebody is.
    Waiting,
    /// It stands in the chat, which the person has on screen.
    Seen,
    /// The person closed or saw the same one within a day.
    Over,
    Withdrawn,
    /// There was none to withdraw.
    NotThere,
}

/// A device was asked to ring and has not said yet that it did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Asked {
    pub device: String,
    pub until: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Open {
    pub key: String,
    pub sender: String,
    pub named: bool,
    pub notification: Notification,
    /// Consoles were told of it, so they have to be told when it goes.
    pub out: bool,
    /// Every open console shows it, not only the one that was asked.
    pub everywhere: bool,
    /// Somebody made the sound, or none is to be made.
    pub rang: bool,
    pub asked: Option<Asked>,
    /// The devices that were asked and did not say that they showed it.
    pub tried: BTreeSet<String>,
    pub asks: BTreeMap<String, u32>,
    /// Where it was before somebody's eyes, and since when.
    pub shown: BTreeMap<String, i64>,
    /// Its chat is on screen: when to look whether anybody reacted.
    pub look_at: Option<i64>,
    /// When the person's way is next, if nobody reacts.
    #[serde(default)]
    pub way_due: Option<i64>,
    /// The news that the way was told of.
    #[serde(default)]
    pub told_way: Option<u64>,
}

/// One that is over, so that the same one does not ring again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Over {
    print: String,
    at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// The time of the last step, to notice a clock that was set back.
    clock: i64,
    /// Of the last change. Always rises, also when the state was lost: at least
    /// the time in milliseconds.
    revision: u64,
    pub(super) open: Vec<Open>,
    over: BTreeMap<String, Over>,
    /// When there was a sound, by who made it: see [`lanes`].
    pub(super) sounds: BTreeMap<String, Vec<i64>>,
    /// What the person's way is to be told, by the notification's id. One that is
    /// over stays until it was taken back there.
    lines: BTreeMap<String, Line>,
    /// When this process began.
    #[serde(skip)]
    began: i64,
    /// Of the step that is going on.
    #[serde(skip)]
    rules: Rules,
    #[serde(skip)]
    devices: Devices,
}

#[derive(Debug, Clone, Default)]
struct Devices(BTreeMap<String, Device>);

/// Two states are the same when what is on disk of them is.
impl PartialEq for Devices {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// What `event` at `now` (epoch ms) makes of `state`, what to do about it, in
/// this order, and for a [`Event::Send`] what to answer. Whatever was due by
/// then happens too.
pub fn decide(
    mut state: State,
    event: Event,
    rules: &Rules,
    now: i64,
) -> (State, Vec<Action>, Option<Outcome>) {
    let mut actions = Vec::new();
    state.rules = rules.clone();
    if now < state.clock {
        state.set_back(state.clock - now);
    }
    state.clock = now;
    let outcome = state.hear(event, now, &mut actions);
    state.what_is_due(now, &mut actions);
    state.ways_due(now, &mut actions);
    state.rules = Rules::default();
    (state, actions, outcome)
}

/// The words of one, as a print: what is over keeps no word.
fn print(send: &Sending) -> String {
    let words = serde_json::json!([send.title, send.text, send.link]);
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, words.to_string().as_bytes())
        .simple()
        .to_string()
}

fn print_of(open: &Notification) -> String {
    print(&Sending {
        title: open.title.clone(),
        text: open.text.clone(),
        link: open.link.clone(),
        ..Sending::default()
    })
}

impl State {
    /// The ones consoles were told of, the last changed one last.
    pub fn open(&self) -> Vec<Notification> {
        self.open_where(|_| true)
    }

    /// Those that `device` shows: what is on every console, and what it was
    /// asked to show.
    pub fn open_on(&self, device: &str) -> Vec<Notification> {
        self.open_where(|open| {
            let asked = open.asked.as_ref();
            open.everywhere
                || open.shown.contains_key(device)
                || asked.is_some_and(|asked| asked.device == device)
        })
    }

    fn open_where(&self, there: impl Fn(&Open) -> bool) -> Vec<Notification> {
        let open = self.open.iter().filter(|open| open.out && there(open));
        let mut open: Vec<_> = open.map(|open| open.notification.clone()).collect();
        open.sort_by_key(|notification| notification.revision);
        open
    }

    /// Whether nothing has to be written: devices say every few seconds that
    /// they are there, and that is not kept.
    pub fn is_the_same_on_disk(&self, before: &Self) -> bool {
        let at_that_time = Self {
            clock: before.clock,
            ..self.clone()
        };
        at_that_time == *before
    }

    /// As it is on disk after somebody else wrote it, with the devices that
    /// `before` knew: they said that they are there, and do not say so again
    /// for a while.
    pub fn with_devices_of(self, before: Self) -> Self {
        Self {
            devices: before.devices,
            began: before.began,
            ..self
        }
    }

    /// When something is due next.
    pub fn next_due(&self) -> Option<i64> {
        let of_open = self.open.iter().flat_map(|open| {
            [
                open.asked.as_ref().map(|asked| asked.until),
                open.look_at,
                open.way_due,
                (open.notification.urgency != Urgency::Urgent)
                    .then_some(open.notification.at_ms + DAY_MS),
            ]
        });
        let of_lines = self.lines.values().filter_map(Line::due);
        of_open.flatten().chain(of_lines).min()
    }

    /// The clock was set back by `by`, and every time that is kept goes with it.
    fn set_back(&mut self, by: i64) {
        for device in self.devices.0.values_mut() {
            device.set_back(by);
        }
        for open in &mut self.open {
            open.notification.at_ms -= by;
            let waits = open.asked.as_mut().map(|asked| &mut asked.until);
            let waits = waits.into_iter().chain(open.look_at.as_mut());
            let waits = waits.chain(open.way_due.as_mut());
            for at in waits.chain(open.shown.values_mut()) {
                *at -= by;
            }
        }
        self.began -= by;
        self.lines.values_mut().for_each(|line| line.set_back(by));
        let over = self.over.values_mut().map(|over| &mut over.at);
        for at in over.chain(self.sounds.values_mut().flatten()) {
            *at -= by;
        }
    }

    pub(super) fn bump(&mut self, now: i64) -> u64 {
        self.revision = (self.revision + 1).max(u64::try_from(now).unwrap_or(0));
        self.revision
    }

    /// This process has read it from disk. Nothing that is due is done yet.
    pub fn begin(&mut self, now: i64) {
        if now < self.clock {
            self.set_back(self.clock - now);
            self.clock = now;
        }
        self.ways_restarted(now);
        // One that was asked gets its time to say so once more.
        for asked in self.open.iter_mut().filter_map(|open| open.asked.as_mut()) {
            asked.until = asked.until.max(now + SHOWN_MS);
        }
    }

    fn hear(&mut self, event: Event, now: i64, actions: &mut Vec<Action>) -> Option<Outcome> {
        match event {
            Event::Send(send) => return Some(self.send(send, now, actions)),
            Event::Withdraw { key, sender, id } => {
                let its = |open: &Open| {
                    open.key == key || (open.sender == sender && open.notification.id == id)
                };
                let Some(at) = self.open.iter().position(its) else {
                    return Some(Outcome::NotThere);
                };
                let key = self.open[at].key.clone();
                self.close(at, now, actions);
                // Should it happen again, that is news.
                self.over.remove(&key);
                return Some(Outcome::Withdrawn);
            }
            Event::ChatGone { session_id, off } => {
                if off {
                    self.drop_lines_of(&session_id);
                }
                for at in (0..self.open.len()).rev() {
                    if self.open[at].notification.session_id.as_ref() == Some(&session_id) {
                        self.close(at, now, actions);
                    }
                }
            }
            Event::Close { id } => {
                let its = |open: &Open| open.notification.id == id;
                if let Some(at) = self.open.iter().position(its) {
                    self.close(at, now, actions);
                }
            }
            Event::Present(presence) => self.present(presence, now, actions),
            Event::Shown {
                device,
                id,
                revision,
            } => self.shown(device, &id, revision, now),
            Event::Way {
                id,
                op,
                revision,
                reached,
            } => self.way_answered(&id, (op, revision), reached, now, actions),
            Event::Restarted => self.begin(now),
            Event::Tick => {}
        }
        None
    }

    fn send(&mut self, mut send: Sending, now: i64, actions: &mut Vec<Action>) -> Outcome {
        // One thing at a time is urgent for a chat's agents.
        let stays = |open: &Open| {
            let it = &open.notification;
            it.urgency == Urgency::Urgent
                && it.by_agent
                && it.session_id == send.session_id
                && open.key != send.key
        };
        let others = |open: &&Open| {
            let it = &open.notification;
            it.urgency == Urgency::Urgent && !it.by_agent && open.key != send.key
        };
        let enough = match send.by_agent {
            true => self.open.iter().any(stays),
            false => self.open.iter().filter(others).count() >= MOST_URGENT,
        };
        if send.urgency == Urgency::Urgent && enough {
            send.urgency = Urgency::Normal;
        }
        let print = print(&send);
        if let Some(at) = self.open.iter().position(|open| open.key == send.key) {
            return self.send_again(at, send, &print, now, actions);
        }
        let over = self.over.get(&send.key);
        if !send.again && over.is_some_and(|over| over.print == print && over.at + DAY_MS > now) {
            return Outcome::Over;
        }
        self.over.remove(&send.key);
        self.make_room(now, actions);
        let revision = self.bump(now);
        self.open.push(Open {
            key: send.key,
            sender: send.sender,
            named: send.named,
            notification: Notification {
                id: send.id,
                title: send.title,
                text: send.text,
                session_id: send.session_id,
                by_agent: send.by_agent,
                topic: send.topic,
                urgency: send.urgency,
                link: send.link,
                revision,
                news: revision,
                at_ms: now,
            },
            out: false,
            everywhere: false,
            rang: false,
            asked: None,
            tried: BTreeSet::new(),
            asks: BTreeMap::new(),
            shown: BTreeMap::new(),
            look_at: None,
            way_due: None,
            told_way: None,
        });
        self.tell(self.open.len() - 1, now, actions)
    }

    /// The same one: with the same words nothing happens, and other words
    /// replace them without a sound, unless it is to ring again.
    fn send_again(
        &mut self,
        at: usize,
        send: Sending,
        print: &str,
        now: i64,
        actions: &mut Vec<Action>,
    ) -> Outcome {
        let before = &self.open[at];
        let same =
            print_of(&before.notification) == print && before.notification.urgency == send.urgency;
        if same && !send.again {
            return self.stands(at);
        }
        let revision = self.bump(now);
        let open = &mut self.open[at];
        let notification = &mut open.notification;
        notification.title = send.title;
        notification.text = send.text;
        notification.link = send.link;
        notification.topic = send.topic;
        notification.session_id = send.session_id;
        notification.urgency = send.urgency;
        notification.revision = revision;
        if !send.again {
            if open.out {
                open.everywhere = true;
                actions.push(Action::Show {
                    notification: open.notification.clone(),
                    ring: None,
                    all: true,
                });
            }
            return self.stands(at);
        }
        notification.news = revision;
        notification.at_ms = now;
        open.rang = false;
        open.asked = None;
        open.look_at = None;
        open.way_due = None;
        open.tried.clear();
        open.asks.clear();
        open.shown.clear();
        self.tell(at, now, actions)
    }

    pub(super) fn stands(&self, at: usize) -> Outcome {
        let open = &self.open[at];
        match open.look_at {
            Some(_) => Outcome::Seen,
            None if open.rang || open.asked.is_some() => Outcome::Told,
            // Asked of the way, which says soon whether it took it.
            None if open.told_way == Some(open.notification.news) => Outcome::Told,
            None => Outcome::Waiting,
        }
    }

    fn what_is_due(&mut self, now: i64, actions: &mut Vec<Action>) {
        for at in (0..self.open.len()).rev() {
            let open = &mut self.open[at];
            let old = open.notification.at_ms + DAY_MS <= now;
            if old && open.notification.urgency != Urgency::Urgent {
                self.close(at, now, actions);
                continue;
            }
            if open.asked.as_ref().is_some_and(|asked| asked.until <= now)
                && let Some(asked) = open.asked.take()
            {
                // It isn't there, whatever it said last: the next word of it is
                // that it is back.
                self.devices.0.remove(&asked.device);
                self.open[at].tried.insert(asked.device);
                self.ring(at, now, actions);
            } else if open.look_at.is_some_and(|look| look <= now) {
                self.ring_if_not_too_often(at, now, actions);
            }
        }
        self.over.retain(|_, over| over.at + DAY_MS > now);
        self.sounds.retain(|_, sounds| {
            sounds.retain(|sound| sound + SPAN_MS > now);
            !sounds.is_empty()
        });
    }

    pub(super) fn close(&mut self, at: usize, now: i64, actions: &mut Vec<Action>) {
        let open = self.open.remove(at);
        if open.named {
            let print = print_of(&open.notification);
            self.over.insert(open.key, Over { print, at: now });
        }
        while self.over.len() > MOST_OVER {
            let oldest = self.over.iter().min_by_key(|(_, over)| over.at);
            let Some(oldest) = oldest.map(|(key, _)| key.clone()) else {
                break;
            };
            self.over.remove(&oldest);
        }
        let revision = self.bump(now);
        self.take_back_from_way(&open.notification.id, revision, now);
        if open.out {
            actions.push(Action::TakeBack {
                id: open.notification.id,
                revision,
            });
        }
    }

    /// For one more.
    fn make_room(&mut self, now: i64, actions: &mut Vec<Action>) {
        while self.open.len() >= MOST_OPEN {
            let urgent = |open: &Open| open.notification.urgency == Urgency::Urgent;
            let oldest = self.open.iter().position(|open| !urgent(open));
            self.close(oldest.unwrap_or(0), now, actions);
        }
    }
}

#[cfg(test)]
#[path = "decide_tests.rs"]
mod tests;
