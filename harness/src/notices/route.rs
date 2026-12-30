//! Who gets told, and how it goes on until somebody has seen it: one sound, on
//! one device, and never left to a guess. A device that was asked has to say
//! that it showed the notice; what the person did not react to goes to the
//! phone too; and what nobody could be told rings on the first device that is
//! there again.

use super::Kind;
use super::decide::{Action, Device, IN_USE_MS, MARGIN_MS, Presence, State, THERE_MS};
use super::open::Asked;
use super::phone::{Answer, Line, Op, worth_until};

/// How long a console has to say that it showed a notice.
pub(crate) const SHOWN_MS: i64 = 10_000;
/// The phone gets what nobody reacted to for this long.
pub(crate) const REACTION_MS: i64 = 120_000;
/// How often one device is asked for the same thing without ever saying that it
/// showed it: one that never says so must not ring for ever.
pub(crate) const MOST_ASKS: u32 = 3;

pub(super) enum Way {
    Device(String),
    Phone,
    Nobody,
}

impl State {
    /// Tell of a notice nobody was told of yet (this revision).
    pub(super) fn tell(&mut self, open: usize, now: i64, actions: &mut Vec<Action>) {
        self.open[open].told_at = now;
        let notice = self.open[open].notice.clone();
        // A conversation that is done and on screen makes none at all.
        let on_screen: Vec<(String, i64)> = if notice.kind.needs_person() {
            self.looking_at(&notice.session_id, now)
        } else {
            Vec::new()
        };
        let Some(last) = on_screen.iter().map(|(_, used)| *used).max() else {
            return self.ring(open, now, actions);
        };
        let at = notice.at_ms;
        let open_notice = &mut self.open[open];
        open_notice
            .shown
            .extend(on_screen.into_iter().map(|(device, _)| (device, at)));
        if open_notice.out {
            // It replaces one that is shown elsewhere.
            actions.push(Action::Show {
                notice,
                ring: None,
                all: false,
            });
        }
        self.open[open].look_at = Some(last + IN_USE_MS + 1);
        if last > at + MARGIN_MS {
            self.was_noticed(open, now, actions);
        }
    }

    /// The devices in use that have `chat` on screen, and when each was used.
    fn looking_at(&self, chat: &str, now: i64) -> Vec<(String, i64)> {
        self.devices
            .iter()
            .filter(|(_, device)| device.in_use(now) && device.chats.iter().any(|on| on == chat))
            .filter_map(|(id, device)| Some((id.clone(), device.used_at?)))
            .collect()
    }

    pub(super) fn is_in_use(&self, device: &str, now: i64) -> bool {
        let device = self.devices.get(device);
        device.is_some_and(|device| device.in_use(now))
    }

    pub(super) fn is_on_screen(&self, chat: &str, now: i64) -> bool {
        !self.looking_at(chat, now).is_empty()
    }

    /// The person knows: the phone needn't ring for it. How a turn ended is
    /// settled with that; what waits stays until it is answered.
    fn was_noticed(&mut self, open: usize, now: i64, actions: &mut Vec<Action>) {
        let notice = &mut self.open[open];
        notice.noticed = true;
        notice.asked = None;
        notice.phone_at = None;
        let looked_at = notice.look_at.take().is_some() || !notice.out;
        if let Some(line) = self.phone.get_mut(&notice.notice.id) {
            line.not_needed();
        }
        let ended = matches!(notice.notice.kind, Kind::Failed | Kind::Limit);
        if ended && looked_at {
            self.close(open, now, actions);
        }
    }

    /// The phone can still be told of this revision.
    fn phone_is_a_way(&self, open: usize, now: i64) -> bool {
        let open = &self.open[open];
        self.rules.there
            && self.rules.takes(open.notice.kind)
            && now < worth_until(open)
            && !self.phone_failed(open)
    }

    /// The phone has this revision, or is just being asked, for the first time
    /// or again.
    fn phone_has(&self, open: usize) -> bool {
        let open = &self.open[open];
        let line = self.phone.get(&open.notice.id);
        open.phoned && (!self.phone_failed(open) || line.is_some_and(Line::is_sending))
    }

    /// Nobody made a sound for it, and nobody saw it.
    pub(super) fn nobody_heard(&self, open: usize) -> bool {
        let notice = &self.open[open];
        !notice.rang && !notice.noticed && !self.phone_has(open)
    }

    pub(super) fn way(&self, open: usize, now: i64) -> Way {
        let notice = &self.open[open];
        let kind = notice.notice.kind;
        let last_used = |in_use: bool| {
            self.devices
                .iter()
                .filter(|(id, device)| {
                    device.shows.any(kind)
                        && !notice.tried.contains(*id)
                        && (!in_use || device.in_use(now))
                })
                .max_by_key(|(_, device)| device.used_at)
                .map(|(id, _)| id.clone())
        };
        if let Some(device) = last_used(true) {
            return Way::Device(device);
        }
        let line = self.phone.get(&notice.notice.id);
        let goes_on = line.is_some_and(Line::wants_to_send);
        if kind == Kind::Done && (self.rules.quiet || goes_on) {
            // With nobody at a device it is there in the morning, or the phone
            // is asked again.
            return Way::Nobody;
        }
        if !notice.phoned && self.phone_is_a_way(open, now) {
            return Way::Phone;
        }
        // Not heard of lately isn't gone: an idle console says nothing. If it
        // is gone after all, it won't say that it showed the notice.
        last_used(false)
            .or_else(|| {
                let unknown =
                    |id: &&String| !notice.tried.contains(*id) && !self.devices.contains_key(*id);
                notice.shown.keys().find(unknown).cloned()
            })
            .map_or(Way::Nobody, Way::Device)
    }

    /// `device` has to say that it shows it.
    fn ask(&mut self, open: usize, device: String, now: i64) {
        let notice = &mut self.open[open];
        *notice.asks.entry(device.clone()).or_default() += 1;
        notice.rang = true;
        notice.asked = Some(Asked {
            device,
            until: now + SHOWN_MS,
        });
        if notice.notice.kind.needs_person() {
            if !notice.phoned {
                notice.phone_at.get_or_insert(now + REACTION_MS);
            }
        } else if let Some(line) = self.phone.get_mut(&notice.notice.id) {
            // One sound for what is done: the phone is only asked again if this
            // device does not say that it showed it.
            line.not_before(now + SHOWN_MS);
        }
    }

    /// Every open console shows it, without a sound.
    pub(super) fn show_everywhere(&self, open: usize, actions: &mut Vec<Action>) {
        actions.push(Action::Show {
            notice: self.open[open].notice.clone(),
            ring: None,
            all: true,
        });
    }

    /// Have one of them make the sound: the device in use, else the phone, else
    /// the device used last.
    pub(super) fn ring(&mut self, open: usize, now: i64, actions: &mut Vec<Action>) {
        let way = self.way(open, now);
        let kind = self.open[open].notice.kind;
        // Without a phone, what needs the person is on every console.
        let all = kind.needs_person() && !self.phone_is_a_way(open, now);
        let is_phone = matches!(way, Way::Phone);
        // One that is only away for now gets it when it is back. With somebody
        // at a device, that waits for them to react.
        let at_hand = matches!(&way, Way::Device(id) if self.is_in_use(id, now));
        let phone_away = kind.needs_person()
            && self.rules.takes(kind)
            && !self.rules.there
            && !self.open[open].phoned
            && !at_hand;
        self.open[open].out = true;
        self.open[open].look_at = None;
        let ring = match way {
            Way::Device(device) => {
                self.ask(open, device.clone(), now);
                Some(device)
            }
            Way::Phone | Way::Nobody => {
                self.open[open].rang = false;
                None
            }
        };
        actions.push(Action::Show {
            notice: self.open[open].notice.clone(),
            ring,
            all,
        });
        if is_phone || phone_away {
            self.tell_phone(open, now);
        }
    }

    /// The waits of the open notices.
    pub(super) fn go_on(&mut self, now: i64, actions: &mut Vec<Action>) {
        self.drop_old(now, actions);
        let due = |at: Option<i64>| at.is_some_and(|at| at <= now);
        for open in (0..self.open.len()).rev() {
            let notice = &mut self.open[open];
            if due(notice.asked.as_ref().map(|asked| asked.until))
                && let Some(asked) = notice.asked.take()
            {
                // It isn't there, whatever it said last: the next word of it is
                // that it is back.
                self.devices.remove(&asked.device);
                notice.tried.insert(asked.device);
                self.ring(open, now, actions);
            }
            let notice = &mut self.open[open];
            if due(notice.look_at) {
                // It was on screen, and nobody was there.
                notice.look_at = None;
                let reaction = notice.notice.at_ms + REACTION_MS;
                let somebody = self.devices.values().any(|device| device.in_use(now));
                if self.phone_is_a_way(open, now) && !somebody {
                    self.open[open].phone_at = Some(reaction);
                } else {
                    self.ring(open, now, actions);
                }
            }
            if due(self.open[open].phone_at) {
                self.open[open].phone_at = None;
                self.nobody_reacted(open, now, actions);
            }
        }
    }

    /// The phone's turn. It may have been switched off since, or be away.
    fn nobody_reacted(&mut self, open: usize, now: i64, actions: &mut Vec<Action>) {
        let is_a_way = self.phone_is_a_way(open, now);
        if !is_a_way && !self.open[open].rang {
            return self.ring(open, now, actions);
        }
        let notice = &self.open[open];
        if notice.phoned || !self.rules.takes(notice.notice.kind) {
            return;
        }
        self.tell_phone(open, now);
        if !is_a_way {
            return self.show_everywhere(open, actions);
        }
        let notice = &mut self.open[open];
        if !std::mem::replace(&mut notice.out, true) {
            actions.push(Action::Show {
                notice: notice.notice.clone(),
                ring: None,
                all: false,
            });
        }
    }

    pub(super) fn shown(
        &mut self,
        device: String,
        id: &str,
        revision: u64,
        now: i64,
        actions: &mut Vec<Action>,
    ) {
        let Some(at) = self.open.iter().position(|open| {
            open.notice.id == id && (open.notice.news..=open.notice.revision).contains(&revision)
        }) else {
            return;
        };
        let open = &mut self.open[at];
        open.shown.insert(device.clone(), now);
        // It is there after all.
        let is_late = open.tried.remove(&device);
        open.asks.remove(&device);
        let asked = open.asked.as_ref();
        let is_asked = asked.is_some_and(|asked| asked.device == device);
        if open.notice.kind == Kind::Done && (is_asked || is_late) {
            // It rang there, however late that is said: once is enough.
            open.rang = true;
            open.asked = None;
            if let Some(line) = self.phone.get_mut(id) {
                line.not_needed();
            }
        } else if is_asked {
            open.asked = None;
        }
        // It is on a console nobody knew was there, and nobody made a sound:
        // after a restart, say. With nobody to make one, it stays as it is.
        if self.open[at].notice.kind.needs_person()
            && self.nobody_heard(at)
            && !matches!(self.way(at, now), Way::Nobody)
        {
            self.ring(at, now, actions);
        }
    }

    pub(super) fn present(&mut self, said: Presence, now: i64, actions: &mut Vec<Action>) {
        let id = said.device;
        if said.gone {
            self.devices.remove(&id);
            for open in &mut self.open {
                if let Some(asked) = open.asked.as_mut().filter(|asked| asked.device == id) {
                    asked.until = now;
                }
                if open.look_at.is_some() && open.shown.contains_key(&id) {
                    open.look_at = Some(now);
                }
            }
            return;
        }
        let before = self.devices.get(&id);
        let away = before.is_none_or(|device| now - device.heard_at > THERE_MS);
        let idle = before.is_none_or(|device| !device.in_use(now));
        let used_at = said
            .used_ago
            .map(|ago| now - ago)
            .max(before.and_then(|device| device.used_at));
        let device = Device {
            used_at,
            heard_at: now,
            chats: said.chats,
            shows: said.shows,
        };
        self.devices.insert(id.clone(), device.clone());
        for open in (0..self.open.len()).rev() {
            let notice = &self.open[open];
            let since = notice.shown.get(&id).copied().or_else(|| {
                // They opened it, from the list or from the phone.
                let on_screen = device.chats.contains(&notice.notice.session_id);
                (on_screen && notice.notice.kind == Kind::NeedsYou).then_some(notice.notice.at_ms)
            });
            if !notice.noticed && since.is_some_and(|since| device.used_since(since)) {
                self.was_noticed(open, now, actions);
            }
        }
        if let Some(used_at) = device.used_at.filter(|_| device.in_use(now)) {
            let at = used_at - MARGIN_MS - 1;
            for chat in &device.chats {
                self.seen(chat, at, now, actions);
                // How a turn ended, held so far, is seen with the rest.
                let ended = self.ended.get(chat);
                if ended.is_some_and(|ended| ended.at <= at && self.is_held(chat)) {
                    self.ended.remove(chat);
                }
            }
        }
        if away || (idle && device.in_use(now)) {
            self.catch_up(&id, &device, now, actions);
        }
    }

    /// A device is there again: what nobody could be told rings now, with one
    /// sound for all of it.
    fn catch_up(&mut self, id: &str, device: &Device, now: i64, actions: &mut Vec<Action>) {
        let mut rings: Option<String> = None;
        for open in 0..self.open.len() {
            let nobody_heard = self.nobody_heard(open);
            let notice = &mut self.open[open];
            let asks = notice.asks.get(id).copied().unwrap_or_default();
            if asks < MOST_ASKS {
                notice.tried.remove(id);
            }
            if !notice.out || !nobody_heard || !device.shows.any(notice.notice.kind) {
                continue;
            }
            if asks >= MOST_ASKS {
                // Once it says that it shows it, it rings ([`Self::shown`]).
                self.show_everywhere(open, actions);
                continue;
            }
            let done = notice.notice.kind == Kind::Done;
            if done && matches!(self.way(open, now), Way::Nobody) {
                continue;
            }
            if let Some(rings) = &rings {
                self.ask(open, rings.clone(), now);
                self.show_everywhere(open, actions);
            } else {
                self.ring(open, now, actions);
                rings = self.open[open]
                    .asked
                    .as_ref()
                    .map(|asked| asked.device.clone());
            }
        }
    }

    /// Nothing rings again. A call that was on its way may have rung; a console
    /// that was asked gets its time to say so once more.
    pub(super) fn restarted(&mut self, now: i64, actions: &mut Vec<Action>) {
        for open in &mut self.open {
            if let Some(asked) = &mut open.asked {
                asked.until = asked.until.max(now + SHOWN_MS);
            }
        }
        let cut_off: Vec<(String, (Op, u64))> = self
            .phone
            .iter()
            .filter_map(|(id, line)| Some((id.clone(), line.on_its_way()?)))
            .collect();
        for (id, call) in cut_off {
            self.phone_said(&id, call, Answer::Unknown, now, actions);
        }
    }
}
