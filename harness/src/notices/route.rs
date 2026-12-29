//! Who gets told, and how it goes on until somebody has seen it: one sound, on
//! one device, and never left to a guess. A device that was asked has to say
//! that it showed the notice, or the next one is asked; and what nobody could be
//! told rings on the first device that is there again.

use super::Kind;
use super::decide::{Action, Device, IN_USE_MS, MARGIN_MS, Presence, State, THERE_MS};
use super::loudness::How;
use super::open::Asked;

/// How long a console has to say that it showed a notice.
pub(crate) const SHOWN_MS: i64 = 10_000;
/// How often one device is asked for the same thing without ever saying that it
/// showed it: one that never says so must not ring for ever.
pub(crate) const MOST_ASKS: u32 = 3;

impl State {
    /// Tell of a notice nobody was told of yet (this revision).
    pub(super) fn tell(&mut self, open: usize, now: i64, actions: &mut Vec<Action>) {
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

    pub(super) fn is_on_screen(&self, chat: &str, now: i64) -> bool {
        !self.looking_at(chat, now).is_empty()
    }

    /// The person knows. How a turn ended is settled with that; what waits stays
    /// until it is answered.
    fn was_noticed(&mut self, open: usize, now: i64, actions: &mut Vec<Action>) {
        let notice = &mut self.open[open];
        notice.noticed = true;
        notice.asked = None;
        let looked_at = notice.look_at.take().is_some() || !notice.out;
        let ended = matches!(notice.notice.kind, Kind::Failed | Kind::Limit);
        if ended && looked_at {
            self.close(open, now, actions);
        }
    }

    /// Nobody made a sound for it, and nobody saw it.
    pub(super) fn nobody_heard(&self, open: usize) -> bool {
        let notice = &self.open[open];
        !notice.rang && !notice.noticed
    }

    /// It was kept quiet, and nobody saw it either.
    pub(super) fn is_owed(&self, open: usize) -> bool {
        self.open[open].owed && !self.open[open].noticed
    }

    /// The device to ask next: the one in use, else the one used last.
    pub(super) fn way(&self, open: usize, now: i64) -> Option<String> {
        let notice = &self.open[open];
        let last_used = |in_use: bool| {
            self.devices
                .iter()
                .filter(|(id, device)| {
                    device.shows.any(notice.notice.kind)
                        && !notice.tried.contains(*id)
                        && (!in_use || device.in_use(now))
                })
                .max_by_key(|(_, device)| device.used_at)
                .map(|(id, _)| id.clone())
        };
        // Not heard of lately isn't gone: an idle console says nothing. If it
        // is gone after all, it won't say that it showed the notice.
        last_used(true).or_else(|| last_used(false)).or_else(|| {
            let unknown =
                |id: &&String| !notice.tried.contains(*id) && !self.devices.contains_key(*id);
            notice.shown.keys().find(unknown).cloned()
        })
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
        let notice = &notice.notice;
        let (chat, asks) = (notice.session_id.clone(), notice.asks);
        self.action_rings(&chat, asks, now);
    }

    /// Every open console shows it, without a sound.
    pub(super) fn show_everywhere(&self, open: usize, actions: &mut Vec<Action>) {
        actions.push(Action::Show {
            notice: self.open[open].notice.clone(),
            ring: None,
            all: true,
        });
    }

    /// Have one of them make the sound, and show what needs the person on every
    /// console.
    ///
    /// The only way to a sound but [`Self::catch_up`]'s, so what is off ends here,
    /// whenever it was switched off.
    pub(super) fn ring(&mut self, open: usize, now: i64, actions: &mut Vec<Action>) {
        let how = self.how_open(open);
        if how != How::Loud {
            let revision = self.bump(now);
            let notice = &mut self.open[open];
            notice.look_at = None;
            notice.asked = None;
            notice.rang = true;
            notice.owed = true;
            notice.notice.quiet = true;
            notice.notice.revision = revision;
            if how == How::Quiet {
                notice.out = true;
                self.show_everywhere(open, actions);
            }
            return;
        }
        let ring = self.way(open, now);
        let notice = &mut self.open[open];
        notice.out = true;
        notice.look_at = None;
        notice.owed = false;
        notice.rang = ring.is_some();
        actions.push(Action::Show {
            notice: notice.notice.clone(),
            ring: ring.clone(),
            all: notice.notice.kind.needs_person(),
        });
        if let Some(device) = ring {
            self.ask(open, device, now);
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
            if due(self.open[open].look_at) {
                // It was on screen, and nobody was there.
                self.ring(open, now, actions);
            }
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
        } else if is_asked {
            open.asked = None;
        }
        // It rang just before it was switched off.
        let late = open.late.as_ref();
        if late.is_some_and(|(asked, of)| *asked == device && revision <= *of) {
            open.owed = false;
        }
        // It is on a console nobody knew was there, and nobody made a sound:
        // after a restart, say. With nobody to make one, it stays as it is.
        if self.open[at].notice.kind.needs_person()
            && self.nobody_heard(at)
            && self.way(at, now).is_some()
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
                // They opened it, from the list.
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
            let same = rings.clone().filter(|_| self.how_open(open) == How::Loud);
            if let Some(rings) = same {
                self.ask(open, rings, now);
                self.show_everywhere(open, actions);
            } else {
                self.ring(open, now, actions);
                let asked = self.open[open].asked.as_ref();
                rings = asked.map(|asked| asked.device.clone()).or(rings);
            }
        }
    }

    /// Nothing rings again. A console that was asked gets its time to say so once
    /// more.
    pub(super) fn restarted(&mut self, now: i64) {
        for open in &mut self.open {
            if let Some(asked) = &mut open.asked {
                asked.until = asked.until.max(now + SHOWN_MS);
            }
        }
    }
}
