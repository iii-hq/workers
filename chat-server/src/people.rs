//! Who is at a machine now, and what people say of themselves.
//!
//! The first is never written to disk: it is what the connected machines say,
//! and a machine that is gone, or silent for a while, is not in use. The
//! second is a line of each person in the database, without what is over.
//!
//! Neither moves the version of the state. Others are told of what is
//! different from what they were told before, all of it at once and not more
//! often than every [`JOIN_MS`]: when a team of fifty comes in at nine, each
//! machine hears of it a few times, not once for each person.

use std::collections::{BTreeMap, BTreeSet};

use iii_chat_protocol::api::Event;
use iii_chat_protocol::people::{About, PRESENT_FOR_MS, PeopleNow};

/// What happens within this time is told together.
pub const JOIN_MS: i64 = 5_000;

/// A person and one of their machines.
pub type At = (String, String);

#[derive(Default)]
pub struct People {
    /// The machines in use, and until when.
    present: BTreeMap<At, i64>,
    about: BTreeMap<String, About>,
    told: PeopleNow,
    told_at: i64,
}

impl People {
    pub fn new(about: BTreeMap<String, About>) -> Self {
        Self {
            told: PeopleNow {
                about: about.clone(),
                ..PeopleNow::default()
            },
            about,
            ..Self::default()
        }
    }

    pub fn at_machine(&mut self, person: &str, machine: &str, active: bool, now: i64) {
        let at = (person.to_owned(), machine.to_owned());
        if active {
            self.present.insert(at, now + PRESENT_FOR_MS);
        } else {
            self.present.remove(&at);
        }
    }

    pub fn about(&self, person: &str) -> About {
        self.about.get(person).cloned().unwrap_or_default()
    }

    pub fn say(&mut self, person: &str, about: About) {
        if about == About::default() {
            self.about.remove(person);
        } else {
            self.about.insert(person.to_owned(), about);
        }
    }

    /// Of everybody `on_team` tells.
    pub fn now(&self, now: i64, on_team: impl Fn(&str) -> bool) -> PeopleNow {
        let active = self.present.iter().filter(|(_, until)| **until > now);
        let about = self.about.iter().map(|(p, about)| (p, about.at(now)));
        PeopleNow {
            active: active
                .map(|((person, _), _)| person)
                .filter(|person| on_team(person))
                .cloned()
                .collect(),
            about: about
                .filter(|(person, about)| *about != About::default() && on_team(person))
                .map(|(person, about)| (person.clone(), about))
                .collect(),
        }
    }

    /// Machines that are `here` no more are not in use.
    pub fn keep(&mut self, now: i64, here: impl Fn(&str, &str) -> bool) {
        self.present
            .retain(|(person, machine), until| *until > now && here(person, machine));
    }

    /// Who said something that is over now, and what is left of it. It is taken away here.
    pub fn over(&mut self, now: i64) -> Vec<(String, About)> {
        let of = self
            .about
            .iter()
            .map(|(p, about)| (p, about, about.at(now)));
        let over: Vec<_> = of
            .filter(|(_, about, left)| *about != left)
            .map(|(person, _, left)| (person.clone(), left))
            .collect();
        for (person, left) in &over {
            self.say(person, left.clone());
        }
        over
    }

    /// What is different from what was told before; nothing when that was a moment ago.
    pub fn news(&mut self, now: i64, on_team: impl Fn(&str) -> bool) -> Vec<Event> {
        if (now - self.told_at).abs() < JOIN_MS {
            return Vec::new();
        }
        let next = self.now(now, on_team);
        // What was over by itself everybody sees by themselves.
        let mut before = std::mem::take(&mut self.told);
        before.about = before
            .about
            .into_iter()
            .map(|(person, about)| (person, about.at(now)))
            .collect();
        let mut news = Vec::new();
        let people: BTreeMap<String, bool> = next
            .active
            .symmetric_difference(&before.active)
            .map(|person| (person.clone(), next.active.contains(person)))
            .collect();
        if !people.is_empty() {
            news.push(Event::Presence { people });
        }
        let nothing = About::default();
        let names: BTreeSet<&String> = next.about.keys().chain(before.about.keys()).collect();
        let people: BTreeMap<String, About> = names
            .into_iter()
            .map(|person| {
                let of = |now: &'_ PeopleNow| now.about.get(person).cloned();
                (person, of(&next), of(&before))
            })
            .filter(|(_, next, before)| {
                next.as_ref().unwrap_or(&nothing) != before.as_ref().unwrap_or(&nothing)
            })
            .map(|(person, next, _)| (person.clone(), next.unwrap_or_default()))
            .collect();
        if !people.is_empty() {
            news.push(Event::Person { people });
        }
        if !news.is_empty() {
            self.told_at = now;
        }
        self.told = next;
        news
    }
}
