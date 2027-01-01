//! Which device tells the person, and how it goes on until one did: one sound,
//! on one device, and never left to a guess. A device that was asked has to say
//! that it showed the notification, or the next one is asked.
//!
//! These are the rules of the harness's notices (#2946) for devices.

use super::{
    APART_MS, Action, Asked, MOST_ASKS, MOST_OF_ALL, MOST_OF_CHAT, MOST_OF_OTHERS, Outcome,
    Presence, REACTION_MS, SHOWN_MS, SPAN_MS, State,
};
use crate::wire::{Notification, Shows, Urgency};

/// A device used within this is in use.
pub const IN_USE_MS: i64 = 60_000;
/// A device not heard of for longer isn't there.
pub const THERE_MS: i64 = 90_000;
/// A touch counts as one after a notification only this much later: how long a
/// device's word takes to get here varies.
pub const MARGIN_MS: i64 = 1_000;

#[derive(Debug, Clone, Default)]
pub(super) struct Device {
    used_at: Option<i64>,
    heard_at: i64,
    chats: Vec<String>,
    shows: Shows,
}

impl Device {
    fn in_use(&self, now: i64) -> bool {
        now - self.heard_at <= THERE_MS && self.used_at.is_some_and(|at| now - at <= IN_USE_MS)
    }

    fn used_since(&self, at: i64) -> bool {
        self.used_at.is_some_and(|used| used > at + MARGIN_MS)
    }

    pub(super) fn set_back(&mut self, by: i64) {
        self.heard_at -= by;
        self.used_at = self.used_at.map(|at| at - by);
    }

    fn does_something(&self) -> bool {
        self.shows.sound || self.shows.system
    }
}

/// Whose sounds one counts among, and how many those may be.
fn lanes(it: &Notification) -> [(String, usize); 2] {
    let own = match (&it.session_id, it.by_agent) {
        (Some(chat), true) => (format!("chat:{chat}"), MOST_OF_CHAT),
        // The chat they name is only what they say.
        _ => ("others".to_string(), MOST_OF_OTHERS),
    };
    [own, ("all".to_string(), MOST_OF_ALL)]
}

impl State {
    /// Tell of one nobody was told of yet.
    pub(super) fn tell(&mut self, at: usize, now: i64, actions: &mut Vec<Action>) -> Outcome {
        let it = &self.open[at].notification;
        let chat = it.session_id.as_deref().filter(|_| it.stands_in_the_chat());
        if chat.is_some_and(|chat| self.is_on_screen(chat, now)) {
            if it.urgency != Urgency::Urgent {
                self.close(at, now, actions);
                return Outcome::Seen;
            }
            // What is asked stands there before their eyes; perhaps they had
            // just left.
            self.open[at].look_at = Some(now + REACTION_MS);
            return Outcome::Seen;
        }
        if it.urgency == Urgency::Low {
            let there = self.is_anybody_there(now);
            self.show_silently(at, actions);
            self.open[at].rang = true;
            return if there {
                Outcome::Told
            } else {
                Outcome::Waiting
            };
        }
        self.ring_if_not_too_often(at, now, actions);
        self.stands(at)
    }

    /// Every open console shows it, and none makes a sound.
    fn show_silently(&mut self, at: usize, actions: &mut Vec<Action>) {
        let open = &mut self.open[at];
        open.out = true;
        open.everywhere = true;
        open.look_at = None;
        actions.push(Action::Show {
            notification: open.notification.clone(),
            ring: None,
            all: true,
        });
    }

    /// Of one too many there is no sound. With nobody there it keeps its turn:
    /// it is heard with the others once somebody is.
    pub(super) fn ring_if_not_too_often(&mut self, at: usize, now: i64, actions: &mut Vec<Action>) {
        if self.may_sound(at, now) {
            return self.ring(at, now, actions);
        }
        self.show_silently(at, actions);
        self.open[at].rang = self.is_anybody_there(now);
    }

    /// Some device said so lately.
    fn is_anybody_there(&self, now: i64) -> bool {
        let mut devices = self.devices.0.values();
        devices.any(|device| device.does_something() && now - device.heard_at <= THERE_MS)
    }

    fn is_on_screen(&self, chat: &str, now: i64) -> bool {
        let mut devices = self.devices.0.values();
        devices.any(|device| device.in_use(now) && device.chats.iter().any(|on| on == chat))
    }

    /// Not more than the person can bear: something that goes round and round
    /// is shown each time, and heard now and then.
    pub(super) fn may_sound(&self, at: usize, now: i64) -> bool {
        lanes(&self.open[at].notification)
            .iter()
            .all(|(lane, most)| {
                let Some(sounds) = self.sounds.get(lane) else {
                    return true;
                };
                let of_late = sounds
                    .iter()
                    .filter(|sound| **sound + SPAN_MS > now)
                    .count();
                of_late < *most
                    || sounds
                        .iter()
                        .max()
                        .is_none_or(|last| last + APART_MS <= now)
            })
    }

    /// The one used last, of all or of those in use, which did not fail to say that
    /// it showed this one.
    fn device(&self, at: usize, now: i64, in_use: bool) -> Option<String> {
        let tried = &self.open[at].tried;
        let devices = self.devices.0.iter().filter(|(id, device)| {
            device.does_something() && !tried.contains(*id) && (!in_use || device.in_use(now))
        });
        let last = devices.max_by_key(|(_, device)| device.used_at);
        last.map(|(id, _)| id.clone())
    }

    pub(super) fn is_one_in_use(&self, at: usize, now: i64) -> bool {
        self.device(at, now, true).is_some()
    }

    /// Have the device in use make the sound; with none in use the person's way,
    /// if one is on; else the device that was used last.
    pub(super) fn ring(&mut self, at: usize, now: i64, actions: &mut Vec<Action>) {
        let in_use = self.device(at, now, true);
        if in_use.is_none() && self.goes_to_way(at, now) {
            return self.show_silently(at, actions);
        }
        let device = in_use.or_else(|| self.device(at, now, false));
        self.ring_on(at, device, now, actions);
    }

    /// The same without the way.
    pub(super) fn ring_last_used(&mut self, at: usize, now: i64, actions: &mut Vec<Action>) {
        let device = self.device(at, now, false);
        self.ring_on(at, device, now, actions);
    }

    pub(super) fn count_sound(&mut self, at: usize, now: i64) {
        for (lane, _) in lanes(&self.open[at].notification) {
            self.sounds.entry(lane).or_default().push(now);
        }
    }

    fn ring_on(&mut self, at: usize, device: Option<String>, now: i64, actions: &mut Vec<Action>) {
        if device.is_some() {
            self.way_is_not_needed(at);
            self.way_is_next(at, now);
            self.count_sound(at, now);
        }
        let open = &mut self.open[at];
        open.out = true;
        open.look_at = None;
        if let Some(device) = &device {
            *open.asks.entry(device.clone()).or_default() += 1;
            open.asked = Some(Asked {
                device: device.clone(),
                until: now + SHOWN_MS,
            });
        }
        // One that nobody makes a sound for is shown wherever it can be.
        let all = open.notification.urgency == Urgency::Urgent || device.is_none();
        open.everywhere |= all;
        actions.push(Action::Show {
            notification: open.notification.clone(),
            all,
            ring: device,
        });
    }

    pub(super) fn shown(&mut self, device: String, id: &str, revision: u64, now: i64) {
        let Some(at) = self.open.iter().position(|open| {
            let it = &open.notification;
            it.id == id && (it.news..=it.revision).contains(&revision)
        }) else {
            return;
        };
        let open = &mut self.open[at];
        // It is there after all, however late that is said.
        let is_late = open.tried.remove(&device);
        open.asks.remove(&device);
        if is_late
            || open
                .asked
                .as_ref()
                .is_some_and(|asked| asked.device == device)
        {
            open.rang = true;
            open.asked = None;
            open.shown.insert(device, now);
            if is_late {
                self.way_is_not_needed(at);
            }
            return;
        }
        open.shown.insert(device, now);
    }

    pub(super) fn present(&mut self, said: Presence, now: i64, actions: &mut Vec<Action>) {
        let id = said.device;
        if said.gone {
            self.devices.0.remove(&id);
            for open in &mut self.open {
                if let Some(asked) = open.asked.as_mut().filter(|asked| asked.device == id) {
                    asked.until = now;
                }
            }
            return;
        }
        let before = self.devices.0.get(&id);
        let away = before.is_none_or(|device| now - device.heard_at > THERE_MS);
        let idle = before.is_none_or(|device| !device.in_use(now));
        let used_before = before.and_then(|device| device.used_at);
        let device = Device {
            used_at: said.used_ago.map(|ago| now - ago.max(0)).max(used_before),
            heard_at: now,
            chats: said.chats,
            shows: said.shows,
        };
        self.devices.0.insert(id.clone(), device.clone());
        for at in (0..self.open.len()).rev() {
            self.was_seen(at, &id, &device, now, actions);
        }
        if away || (idle && device.in_use(now)) {
            self.catch_up(&id, &device, now, actions);
        }
    }

    /// It was before the person's eyes and they used the device after it: they
    /// know, and nobody has to ring for it.
    fn was_seen(
        &mut self,
        at: usize,
        id: &str,
        device: &Device,
        now: i64,
        actions: &mut Vec<Action>,
    ) {
        let open = &mut self.open[at];
        let it = &open.notification;
        let chat = it.session_id.as_ref().filter(|_| it.stands_in_the_chat());
        let on_screen = chat.is_some_and(|chat| device.chats.contains(chat)) && device.in_use(now);
        let since = open.shown.get(id).copied();
        let since = since.or_else(|| on_screen.then_some(it.at_ms));
        if !since.is_some_and(|since| device.used_since(since)) {
            return;
        }
        // What somebody sent stands nowhere else: the console closes it once it
        // was up long enough to be read.
        if it.urgency != Urgency::Urgent && it.stands_in_the_chat() {
            return self.close(at, now, actions);
        }
        // No need to ring any more.
        self.way_is_not_needed(at);
        let open = &mut self.open[at];
        open.rang = true;
        open.asked = None;
        if open.look_at.take().is_some() {
            open.out = true;
            open.everywhere = true;
            actions.push(Action::Show {
                notification: open.notification.clone(),
                ring: None,
                all: true,
            });
        }
    }

    /// A device is there again: what nobody could be told rings now, with one
    /// sound for all of it.
    fn catch_up(&mut self, id: &str, device: &Device, now: i64, actions: &mut Vec<Action>) {
        if !device.does_something() {
            return;
        }
        let mut sounded = false;
        for at in 0..self.open.len() {
            let open = &mut self.open[at];
            let asks = open.asks.get(id).copied().unwrap_or_default();
            if asks < MOST_ASKS {
                open.tried.remove(id);
            }
            if !open.out || open.rang || open.asked.is_some() || asks >= MOST_ASKS {
                continue;
            }
            if self.is_on_its_way(at) {
                // It may be ringing there at this moment.
                continue;
            }
            if sounded {
                self.way_is_not_needed(at);
                let open = &mut self.open[at];
                open.rang = true;
                open.everywhere = true;
                actions.push(Action::Show {
                    notification: open.notification.clone(),
                    ring: None,
                    all: true,
                });
            } else {
                self.ring(at, now, actions);
                // Not when it goes to the way: the others wait for their turn.
                sounded = self.open[at].asked.is_some();
            }
        }
    }
}
