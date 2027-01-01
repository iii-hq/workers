//! How far the notifications of one account were read, and what of them still
//! waits for an observer.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use super::AccountNotification;

/// GitHub lists some notifications later than others that are newer. Each look
/// goes back this far before the last one, and what was seen is not news.
const OVERLAP: TimeDelta = TimeDelta::minutes(10);
/// A thread changes this long after what was done in it, at most: 20 to 30
/// seconds in December 2026.
const LAG: TimeDelta = TimeDelta::minutes(1);
/// The most between two looks for what the account did itself to be left out.
/// Commits pushed with an old date cannot be told from those that were there,
/// and the longer the pause, the likelier there were some.
const SHORTLY: TimeDelta = TimeDelta::minutes(5);
/// The most that waits for an observer: the newest of the last days.
const MOST: usize = 200;
const KEPT: TimeDelta = TimeDelta::days(7);
/// How often an event goes to an observer whose target fails.
const TRIES: u32 = 5;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Held {
    pub event: AccountNotification,
    /// Once an observer had it: the others that were there then, or shortly
    /// before, and have not had it. Before that it is for whoever observes.
    #[serde(default)]
    owed: Option<BTreeSet<String>>,
    /// How often the target of an observer failed at it.
    #[serde(default)]
    tries: BTreeMap<String, u32>,
}

impl Held {
    pub fn is_for(&self, observer: &str) -> bool {
        self.owed
            .as_ref()
            .is_none_or(|owed| owed.contains(observer))
    }

    /// No observer has had it.
    pub fn unheard(&self) -> bool {
        self.owed.is_none()
    }

    fn is_done(&self) -> bool {
        self.owed.as_ref().is_some_and(BTreeSet::is_empty)
    }
}

/// The state of a thread that was taken in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Seen {
    at: DateTime<Utc>,
    /// The newest thing done in it by then, when that was read.
    #[serde(default)]
    acted: Option<DateTime<Utc>>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Place {
    /// The digest of the token that was last seen to be this account's.
    pub key: String,
    /// What changed until then was taken in. Without it nobody looked yet.
    since: Option<DateTime<Utc>>,
    /// When GitHub last answered for this account, also that nothing changed.
    pub looked: Option<DateTime<Utc>>,
    /// Of the last answer.
    pub etag: Option<String>,
    /// What changed after `since` and was taken in, by thread.
    seen: BTreeMap<String, Seen>,
    /// The newest state of each thread that somebody has not heard yet.
    pub held: BTreeMap<String, Held>,
}

impl Place {
    /// Since when to ask.
    pub fn since(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.since.map(|at| at.max(now - KEPT))
    }

    /// Whether the look before the one at `at` was only a few minutes earlier.
    pub fn looked_shortly_before(&self, at: DateTime<Utc>) -> bool {
        self.looked.is_some_and(|last| (at - last).abs() <= SHORTLY)
    }

    fn knows(&self, event: &AccountNotification) -> bool {
        let seen = self.seen.get(&event.thread_id).map(|seen| seen.at);
        seen.max(self.since)
            .is_some_and(|known| event.updated_at <= known)
    }

    /// What of a list is news, the newest first. Nothing before the first look.
    pub fn news(&self, listed: &[AccountNotification]) -> Vec<AccountNotification> {
        if self.since.is_none() {
            return Vec::new();
        }
        let mut news: Vec<_> = listed.iter().filter(|e| !self.knows(e)).cloned().collect();
        news.sort_by(|a, b| (b.updated_at, &b.thread_id).cmp(&(a.updated_at, &a.thread_id)));
        news.dedup_by(|a, b| a.event_id == b.event_id);
        news
    }

    /// What was done in a thread after this is not accounted for yet.
    pub fn accounted_until(&self, thread: &str) -> Option<DateTime<Utc>> {
        let seen = self.seen.get(thread);
        seen.and_then(|seen| seen.acted)
            .or_else(|| Some(seen.map(|seen| seen.at).max(self.since)? - LAG))
    }

    /// Whether what moved the thread to this state can be something that was
    /// read before: the thread changes a little later than what is done in it.
    pub fn may_have_read(&self, event: &AccountNotification) -> bool {
        let seen = self.seen.get(&event.thread_id);
        let acted = seen.and_then(|seen| seen.acted);
        acted.is_some_and(|acted| event.updated_at - acted <= LAG)
    }

    /// This state of the thread is taken in: no look brings it again.
    pub fn saw(&mut self, event: &AccountNotification, acted: Option<DateTime<Utc>>) {
        let at = event.updated_at;
        self.seen
            .insert(event.thread_id.clone(), Seen { at, acted });
    }

    /// The newest thing done in a thread whose state was taken in.
    pub fn account_for(&mut self, thread: &str, acted: Option<DateTime<Utc>>) {
        if let Some(seen) = self.seen.get_mut(thread) {
            seen.acted = acted;
        }
    }

    /// Takes in what GitHub listed at `at`. The first list is where it starts:
    /// nothing in it is news.
    pub fn take_in(&mut self, events: Vec<AccountNotification>, at: DateTime<Utc>) {
        let before = self.since;
        for mut event in events {
            if self.knows(&event) {
                continue;
            }
            self.saw(&event, None);
            if before.is_some() {
                // Somebody may not have heard what waits already.
                if let Some(held) = self.held.remove(&event.thread_id) {
                    event.omitted_items += held.event.omitted_items;
                    event.add(held.event.items);
                }
                let held = Held {
                    event,
                    owed: None,
                    tries: BTreeMap::new(),
                };
                self.held.insert(held.event.thread_id.clone(), held);
            }
        }
        let since = before.max(Some(at - OVERLAP));
        self.since = since;
        self.seen
            .retain(|_, seen| since.is_none_or(|since| seen.at > since));
    }

    /// Drops what is too old and, when too much waits, first what somebody has
    /// had and then the oldest.
    pub fn trim(&mut self, now: DateTime<Utc>) {
        self.held
            .retain(|_, held| held.event.updated_at > now - KEPT);
        let too_many = self.held.len().saturating_sub(MOST);
        let mut threads = self.oldest_first();
        threads.sort_by_key(|thread| self.held[thread].unheard());
        for thread in threads.into_iter().take(too_many) {
            self.held.remove(&thread);
        }
    }

    /// The threads that wait.
    pub fn oldest_first(&self) -> Vec<String> {
        let mut threads: Vec<_> = self
            .held
            .iter()
            .map(|(thread, held)| (held.event.updated_at, thread.clone()))
            .collect();
        threads.sort();
        threads.into_iter().map(|(_, thread)| thread).collect()
    }

    /// `observer` is done with it: it had it, or its target failed too often.
    /// From the first one on, it waits only for `others`, those it is meant for
    /// that are there or were shortly before.
    pub fn settle(&mut self, thread: &str, observer: &str, others: &BTreeSet<String>) {
        if let Some(held) = self.held.get_mut(thread) {
            held.owed.get_or_insert_with(|| others.clone());
        }
        self.is_not_for(thread, observer);
    }

    /// It is owed to this observer no longer, as when its filters don't take it.
    pub fn is_not_for(&mut self, thread: &str, observer: &str) {
        if let Some(held) = self.held.get_mut(thread)
            && let Some(owed) = &mut held.owed
        {
            owed.remove(observer);
            if held.is_done() {
                self.held.remove(thread);
            }
        }
    }

    /// The target failed. True when it gets the event no more.
    pub fn failed(&mut self, thread: &str, observer: &str) -> bool {
        self.held.get_mut(thread).is_some_and(|held| {
            let tries = held.tries.entry(observer.to_owned()).or_default();
            *tries += 1;
            *tries >= TRIES
        })
    }

    /// Nothing that somebody has had waits any longer for observers that are
    /// not among `known`.
    pub fn wait_only_for(&mut self, known: impl Fn(&str) -> bool) {
        for held in self.held.values_mut() {
            if let Some(owed) = &mut held.owed {
                owed.retain(|observer| known(observer));
            }
        }
        self.held.retain(|_, held| !held.is_done());
    }
}
