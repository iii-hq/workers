//! What only the person can do ([`ItemKind::Action`]) makes one sound per main
//! conversation while it waits, whichever of its agents says it and in whatever
//! words: an agent chooses when it says so.
//!
//! The next one ([`Need`]) is news. It rests until [`PAUSE_MS`] after the last
//! sound: it shows, silently. A turn that ends meanwhile ends the rest, as that
//! would have made a sound by itself. Where nobody can say whether it is the
//! next one or the last in other words, only the hour does.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::Asks;
use super::decide::{Items, State};
use crate::needs_you::{ItemKind, Need};

/// From one sound to the next, in one conversation.
pub(crate) const PAUSE_MS: i64 = 3_600_000;

/// What was told in a conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Told {
    pub at: i64,
    /// A device was asked to ring for it.
    pub rang: bool,
    /// By item id.
    pub needs: BTreeMap<String, Need>,
}

/// What became of what was told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Since {
    /// It still waits.
    Waits,
    /// Nobody can say.
    Unclear,
    Over,
}

impl Told {
    fn since(&self, items: &Items) -> Since {
        let any = |is_it: fn(&Need, &Need) -> bool| {
            actions(items)
                .any(|(id, need)| self.needs.get(id).is_some_and(|told| is_it(told, need)))
        };
        if any(|told, need| told == need) {
            Since::Waits
        } else if any(|told, need| told.since_ms == need.since_ms) {
            Since::Unclear
        } else {
            Since::Over
        }
    }
}

fn actions(items: &Items) -> impl Iterator<Item = (&String, &Need)> {
    let actions = items.iter().filter(|(_, it)| it.kind == ItemKind::Action);
    actions.map(|(id, it)| (id, &it.need))
}

impl State {
    /// What was told in `chat`, and what became of it.
    fn action_told(&self, chat: &str) -> Option<(&Told, Since)> {
        let told = self.actions_told.get(chat)?;
        let since = self.waits_in(chat).map(|items| told.since(items));
        Some((told, since.unwrap_or(Since::Over)))
    }

    /// What waits in `chat` makes no sound now.
    pub(super) fn action_is_silent(&self, chat: &str) -> bool {
        self.action_told(chat)
            .is_some_and(|(told, since)| since == Since::Waits || self.clock < told.at + PAUSE_MS)
    }

    /// Nothing waits in `chat` but what rests.
    pub(super) fn only_rests(&self, chat: &str) -> bool {
        let is_action = |items: &Items| items.values().all(|it| it.kind == ItemKind::Action);
        let told = self.action_told(chat);
        told.is_some_and(|(_, since)| since != Since::Waits)
            && self.waits_in(chat).is_some_and(is_action)
    }

    /// A notice was made of the actions among `items`, all that waits in `chat`.
    pub(super) fn action_is_told(&mut self, chat: &str, items: &Items, now: i64) {
        if actions(items).next().is_some() && !self.action_is_silent(chat) {
            self.remember_actions(chat, items, now, false);
        }
    }

    /// It was told quietly just now. That is no sound, so none is spared for it:
    /// the next one is not held back.
    pub(super) fn action_makes_no_sound(&mut self, chat: &str, now: i64) {
        let told = self.actions_told.get_mut(chat);
        if let Some(told) = told.filter(|told| told.at == now && !told.rang) {
            told.at = now - PAUSE_MS;
        }
    }

    fn remember_actions(&mut self, chat: &str, items: &Items, at: i64, rang: bool) {
        let needs = actions(items).map(|(id, need)| (id.clone(), *need));
        let needs = needs.collect();
        let told = Told { at, rang, needs };
        self.actions_told.insert(chat.to_owned(), told);
    }

    /// A device was asked to ring for what `chat` waits for: the pause counts
    /// from there.
    pub(super) fn action_rings(&mut self, chat: &str, asks: Option<Asks>, now: i64) {
        if asks == Some(Asks::Action)
            && let Some(items) = self.waits_in(chat).cloned()
        {
            self.remember_actions(chat, &items, now, true);
            if !items.iter().any(|(id, item)| self.is_new(chat, id, item)) {
                self.patience.remove(chat);
            }
        }
    }

    /// What waited in `chat` is settled before anybody heard of it. What was
    /// heard earlier still counts.
    pub(super) fn action_was_unheard(&mut self, chat: &str) {
        if self.actions_told.get(chat).is_some_and(|told| !told.rang) {
            self.actions_told.remove(chat);
        }
    }

    /// The conversations where one rests, and until when.
    pub(super) fn rests(&self) -> impl Iterator<Item = (&String, i64)> {
        self.actions_told.keys().filter_map(|chat| {
            let (told, since) = self.action_told(chat)?;
            let mut items = self.waits.get(chat)?.values();
            let waits = items.any(|it| it.kind == ItemKind::Action && it.raised_at >= self.began);
            if since == Since::Waits || !waits || self.patience.contains_key(chat) {
                return None;
            }
            let until = told.at + PAUSE_MS;
            // The turn that said it, or a later one, and no sound since.
            let ended = self.ended.get(chat).filter(|ended| {
                actions(&self.waits[chat]).any(|(_, need)| need.since_ms <= ended.at)
                    && since == Since::Over
                    && ended.at > told.at
                    && self.only_rests(chat)
            });
            Some((chat, ended.map_or(until, |ended| until.min(ended.due))))
        })
    }

    /// Those whose rest is over are told in this step.
    pub(super) fn end_rests(&mut self, now: i64) {
        let due = self.rests().filter(|(_, until)| *until <= now);
        let due: Vec<String> = due.map(|(chat, _)| chat.clone()).collect();
        for chat in due {
            self.actions_told.remove(&chat);
            self.patience.insert(chat, now);
        }
    }

    /// The end of a step: what no longer keeps any silent.
    pub(super) fn forget_actions(&mut self) {
        let chats = self.actions_told.keys();
        let old = chats.filter(|chat| !self.action_is_silent(chat));
        let old: Vec<String> = old.cloned().collect();
        for chat in old {
            self.actions_told.remove(&chat);
        }
    }
}
