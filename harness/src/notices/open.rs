//! The notices that are open, from the moment something is worth one until it is
//! settled. How each of them is told is [`super::route`]'s.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::decide::{Action, DAY_MS, Ended, PATIENCE_MS, State, told_as};
use super::phone::Line;
use super::route::REACTION_MS;
use super::{Asks, Kind, Notice};
use crate::needs_you::ItemKind;

/// A device was asked to ring and has not said yet that it did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Asked {
    pub device: String,
    pub until: i64,
}

/// A notice, and what was shown where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Open {
    pub notice: Notice,
    /// Consoles were told of it, so they have to be told when it goes. One that
    /// was on screen all along is not.
    pub out: bool,
    /// Somebody made the sound, or is asked to.
    pub rang: bool,
    pub asked: Option<Asked>,
    /// The devices that were asked and never said that they showed it.
    pub tried: BTreeSet<String>,
    /// How often each was asked in vain, or is asked now.
    pub asks: BTreeMap<String, u32>,
    /// Where it was before somebody's eyes, and since when.
    pub shown: BTreeMap<String, i64>,
    /// One of those was used after that: the person knows.
    pub noticed: bool,
    /// The phone was asked for this revision.
    #[serde(default)]
    pub phoned: bool,
    /// When this could first be told: from then on what is done is worth
    /// sending there for a while, however long it was held before.
    #[serde(default)]
    pub told_at: i64,
    /// When the phone gets it too, if nobody reacts.
    #[serde(default)]
    pub phone_at: Option<i64>,
    /// It is on screen: when to look whether anybody was there.
    pub look_at: Option<i64>,
    /// When each conversation's turn ended, of those that are done.
    pub ends: BTreeMap<String, i64>,
    /// Those of them that somebody was told of before the news came.
    pub heard: BTreeSet<String>,
}

impl Open {
    fn new(notice: Notice) -> Self {
        Self {
            ends: BTreeMap::new(),
            heard: BTreeSet::new(),
            notice,
            out: false,
            rang: false,
            asked: None,
            tried: BTreeSet::new(),
            asks: BTreeMap::new(),
            shown: BTreeMap::new(),
            noticed: false,
            phoned: false,
            told_at: 0,
            phone_at: None,
            look_at: None,
        }
    }

    /// The clock was set back by `by`.
    pub(super) fn set_back(&mut self, by: i64) {
        let asked = self.asked.as_mut().map(|asked| &mut asked.until);
        let waits = [asked, self.phone_at.as_mut(), self.look_at.as_mut()];
        self.notice.at_ms -= by;
        self.told_at -= by;
        let waits = waits.into_iter().flatten();
        let seen = self.shown.values_mut().chain(self.ends.values_mut());
        for at in waits.chain(seen) {
            *at -= by;
        }
    }

    /// When `chat`'s turn ended, which this tells of.
    fn end_of(&self, chat: &str) -> i64 {
        self.ends.get(chat).copied().unwrap_or(self.notice.at_ms)
    }

    /// When the first conversation is no news any more. What waits on the
    /// person stays until it is settled.
    pub(super) fn old_at(&self) -> Option<i64> {
        let ends = self.notice.members().iter().map(|chat| self.end_of(chat));
        let ends = ends.filter(|_| self.notice.kind != Kind::NeedsYou);
        ends.min().map(|end| end + DAY_MS)
    }
}

impl State {
    pub(super) fn what_is_due(&mut self, now: i64, actions: &mut Vec<Action>) {
        let due: Vec<(String, i64)> = self
            .patience
            .iter()
            .filter(|(_, due)| **due <= now)
            .map(|(chat, due)| (chat.clone(), *due))
            .collect();
        for (chat, due) in due {
            self.patience.remove(&chat);
            self.tell_items(&chat, now);
            let open = self.open_for(&chat, Kind::NeedsYou, due - PATIENCE_MS, now, actions);
            self.tell(open, now, actions);
        }
        // Nobody said how the run ended: in doubt it is a finding.
        for ended in self.ended.values_mut().filter(|ended| ended.due <= now) {
            ended.schedule = None;
        }
        self.tell_ended(now, actions);
        self.tell_done(now, actions);
        self.go_on(now, actions);
        self.call_phone(now, actions);
    }

    fn tell_items(&mut self, chat: &str, now: i64) {
        for (id, waiting) in self.waits.get(chat).into_iter().flatten() {
            self.told.insert(told_as(id, waiting), now);
        }
    }

    /// The turns that failed or stand at a limit, each by itself. Where something
    /// waits, not before that is settled.
    fn tell_ended(&mut self, now: i64, actions: &mut Vec<Action>) {
        let due: Vec<(String, Ended)> = self
            .ended
            .iter()
            .filter(|(_, ended)| ended.kind != Kind::Done && ended.due <= now)
            .filter(|(chat, _)| !self.is_held(chat))
            .map(|(chat, ended)| (chat.clone(), ended.clone()))
            .collect();
        for (chat, ended) in due {
            self.ended.remove(&chat);
            // After a day it is no news any more.
            if ended.at + DAY_MS > now {
                let open = self.open_for(&chat, ended.kind, ended.at, now, actions);
                self.tell(open, now, actions);
            }
        }
    }

    /// The turns that are done, together, with those of an earlier notice that
    /// nobody has noticed yet: one line in the morning, not twenty. Where
    /// something waits, not before that is settled.
    fn tell_done(&mut self, now: i64, actions: &mut Vec<Action>) {
        let ready: BTreeMap<String, i64> = self
            .ended
            .iter()
            .filter(|(chat, ended)| self.is_ready(chat, ended) && ended.due <= now)
            .map(|(chat, ended)| (chat.clone(), ended.at))
            .collect();
        let mut chats = BTreeMap::new();
        for (chat, at) in ready {
            self.ended.remove(&chat);
            if self.is_on_screen(&chat, now) {
                self.seen(&chat, i64::MAX, now, actions);
            } else if at + DAY_MS > now {
                chats.insert(chat, at);
            }
        }
        let Some(first) = chats.keys().next().cloned() else {
            return;
        };
        let at = chats.values().copied().max().unwrap_or(now);
        let unnoticed = self
            .open
            .iter()
            .position(|open| open.notice.kind == Kind::Done && !open.noticed);
        let Some(joined) = unnoticed else {
            let open = self.open_for(&first, Kind::Done, at, now, actions);
            self.add_chats(open, &chats);
            // Their own earlier notices are replaced by this one.
            let id = self.open[open].notice.id.clone();
            for chat in chats.keys() {
                self.leave(chat, i64::MAX, Some(&id), now, actions);
            }
            let open = self.position(&id);
            return self.tell(open, now, actions);
        };
        let id = self.open[joined].notice.id.clone();
        for chat in chats.keys() {
            self.leave(chat, i64::MAX, Some(&id), now, actions);
        }
        let joined = self.position(&id);
        let at = at.max(self.open[joined].notice.at_ms);
        self.renew(joined, Kind::Done, at, now);
        self.add_chats(joined, &chats);
        self.tell(joined, now, actions);
    }

    fn add_chats(&mut self, open: usize, chats: &BTreeMap<String, i64>) {
        let open = &mut self.open[open];
        let mut all = open.notice.members().to_vec();
        for (chat, end) in chats {
            if !all.contains(chat) {
                all.push(chat.clone());
            }
            open.ends.insert(chat.clone(), *end);
            open.heard.remove(chat);
        }
        open.notice.set_members(all);
    }

    fn position(&self, id: &str) -> usize {
        self.open
            .iter()
            .position(|open| open.notice.id == id)
            .expect("only the notices of others were closed")
    }

    pub(super) fn needs_you(&self, chat: &str) -> Option<usize> {
        self.open
            .iter()
            .position(|open| open.notice.kind == Kind::NeedsYou && open.notice.session_id == chat)
    }

    /// The notice of `chat`, now of `kind`: its own one replaced, with its id,
    /// or a new one.
    fn open_for(
        &mut self,
        chat: &str,
        kind: Kind,
        at: i64,
        now: i64,
        actions: &mut Vec<Action>,
    ) -> usize {
        let own = |open: &Open| open.notice.members() == [chat.to_owned()];
        if let Some(open) = self.open.iter().position(own) {
            self.renew(open, kind, at, now);
            return open;
        }
        self.leave(chat, i64::MAX, None, now, actions);
        let asks = self.asks(chat, kind);
        let revision = self.bump(now);
        self.open.push(Open::new(Notice {
            id: format!("n{revision}"),
            session_id: chat.to_owned(),
            kind,
            asks,
            revision,
            news: revision,
            at_ms: at,
            chats: Vec::new(),
        }));
        self.open.len() - 1
    }

    /// Something new in a notice that is there: the same id, and nobody was
    /// told of this revision.
    fn renew(&mut self, open: usize, kind: Kind, at: i64, now: i64) {
        let revision = self.bump(now);
        let asks = self.asks(&self.open[open].notice.session_id, kind);
        let line = self.phone.get(&self.open[open].notice.id);
        let is_asked = self.open[open].asked.is_some() || line.is_some_and(Line::is_sending);
        let is_told = !self.nobody_heard(open) && !is_asked;
        let open = &mut self.open[open];
        let (mut notice, out) = (open.notice.clone(), open.out);
        let ends = std::mem::take(&mut open.ends);
        let mut heard = std::mem::take(&mut open.heard);
        if is_told {
            heard = ends.keys().cloned().collect();
        }
        notice.kind = kind;
        notice.asks = asks;
        notice.revision = revision;
        notice.news = revision;
        notice.at_ms = at;
        *open = Open::new(notice);
        open.out = out;
        if kind == Kind::Done {
            open.ends = ends;
            open.heard = heard;
        }
        if let Some(line) = self.phone.get_mut(&open.notice.id) {
            line.not_needed();
        }
    }

    /// What a notice of `kind` says that `chat` waits for. Not of what came just
    /// now: unless it is settled at once, it is news of its own.
    fn asks(&self, chat: &str, kind: Kind) -> Option<Asks> {
        let items = self.waits.get(chat).filter(|_| kind == Kind::NeedsYou)?;
        let told = items.iter().filter(|(id, item)| !self.is_new(id, item));
        let is_approval =
            told.map(|(_, item)| matches!(item.kind, ItemKind::Approval | ItemKind::Permission));
        Some(match is_approval.max()? {
            true => Asks::Approval,
            false => Asks::Input,
        })
    }

    /// Something else waits in `chat` than before: the approval is given, a
    /// question is left. That is no news, so nobody is told.
    pub(super) fn asks_anew(&mut self, chat: &str, now: i64, actions: &mut Vec<Action>) {
        let asks = self.asks(chat, Kind::NeedsYou);
        let Some(open) = self.needs_you(chat) else {
            return;
        };
        if asks.is_none() || asks == self.open[open].notice.asks {
            return;
        }
        let revision = self.bump(now);
        let notice = &mut self.open[open].notice;
        notice.asks = asks;
        notice.revision = revision;
        self.changed(open, actions);
    }

    /// It changed where it is shown, and nobody is told.
    fn changed(&self, open: usize, actions: &mut Vec<Action>) {
        let open = &self.open[open];
        if open.out {
            actions.push(Action::Show {
                notice: open.notice.clone(),
                ring: None,
                all: false,
            });
        }
    }

    /// What waited, was told and seemed settled is back: a gate that went away
    /// for a moment, say. It shows again, silently, and the phone gets it if
    /// nobody reacts.
    pub(super) fn come_back(&mut self, chat: String, now: i64, actions: &mut Vec<Action>) {
        let open = self.open_for(&chat, Kind::NeedsYou, now, now, actions);
        let open = &mut self.open[open];
        open.out = true;
        open.rang = true;
        open.phone_at = Some(now + REACTION_MS);
        actions.push(Action::Show {
            notice: open.notice.clone(),
            ring: None,
            all: true,
        });
    }

    /// The person has seen how `chat` ended up to `at`.
    pub(super) fn seen(&mut self, chat: &str, at: i64, now: i64, actions: &mut Vec<Action>) {
        self.leave(chat, at, None, now, actions);
    }

    /// `chat` leaves every notice of how a turn ended by `at`, but `keep`. What
    /// waits on the person goes only when it is settled.
    fn leave(
        &mut self,
        chat: &str,
        at: i64,
        keep: Option<&str>,
        now: i64,
        actions: &mut Vec<Action>,
    ) {
        for open in (0..self.open.len()).rev() {
            let notice = &self.open[open].notice;
            if notice.kind != Kind::NeedsYou
                && keep != Some(notice.id.as_str())
                && self.open[open].end_of(chat) <= at
            {
                self.keep_only(open, |_, member| member != chat, now, actions);
            }
        }
    }

    /// What ended a day ago is no news any more, each conversation by itself: a
    /// notice nobody ever notices does not grow for weeks.
    pub(super) fn drop_old(&mut self, now: i64, actions: &mut Vec<Action>) {
        for open in (0..self.open.len()).rev() {
            if self.open[open].old_at().is_some_and(|at| at <= now) {
                let fresh = |open: &Open, chat: &str| open.end_of(chat) + DAY_MS > now;
                self.keep_only(open, fresh, now, actions);
            }
        }
    }

    /// The conversations of a notice that `stays`; without any, it goes.
    fn keep_only(
        &mut self,
        open: usize,
        stays: impl Fn(&Open, &str) -> bool,
        now: i64,
        actions: &mut Vec<Action>,
    ) {
        let before = &self.open[open];
        let members = before.notice.members();
        let rest: Vec<String> = members
            .iter()
            .filter(|member| stays(before, member))
            .cloned()
            .collect();
        if rest.len() == members.len() {
            return;
        }
        if rest.is_empty() {
            return self.close(open, now, actions);
        }
        let revision = self.bump(now);
        let at = open;
        let open = &mut self.open[at];
        open.ends.retain(|chat, _| rest.contains(chat));
        open.notice.revision = revision;
        open.notice.at_ms = open
            .ends
            .values()
            .copied()
            .max()
            .unwrap_or(open.notice.at_ms);
        open.notice.set_members(rest);
        // The news may be gone, and the rest is none.
        self.no_news_left(at);
        self.changed(at, actions);
    }

    /// With somebody told of all the turns in it, there is nothing to ring for.
    pub(super) fn no_news_left(&mut self, open: usize) {
        let open = &mut self.open[open];
        let mut members = open.notice.members().iter();
        if members.all(|chat| open.heard.contains(chat)) {
            open.rang = true;
            open.asked = None;
            if let Some(line) = self.phone.get_mut(&open.notice.id) {
                line.not_needed();
            }
        }
    }

    /// Settled: it goes everywhere it was.
    pub(super) fn close(&mut self, open: usize, now: i64, actions: &mut Vec<Action>) {
        let revision = self.bump(now);
        let Open {
            mut notice, out, ..
        } = self.open.remove(open);
        notice.revision = revision;
        if let Some(line) = self.phone.get_mut(&notice.id) {
            line.take_back(revision, now);
        }
        if out {
            actions.push(Action::TakeBack { notice });
        }
    }
}
