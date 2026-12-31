//! What people say of themselves: their status, what they do, whether they are at one of their machines.
//!
//! The server tells it, and it is only in memory here ([`Around`]). This machine is in use while one of its pages is, and
//! says so to the server when that begins and ends. A pause is one of the person's own preferences; the server is told
//! until when, for the others to see it. What changes for somebody goes to the pages as [`Note::People`], which makes
//! them read no list again.

use std::collections::BTreeSet;

use iii_chat_protocol::api::{
    Event, PEOPLE, PERSON_SET_PROFILE, PERSON_SET_STATUS, PRESENCE_GET, PRESENCE_SET,
};
use iii_chat_protocol::entry::line;
use iii_chat_protocol::people::{
    About, Doing, MAX_JOB, MAX_STATUS, PRESENT_FOR_MS, PeopleGet, PeopleNow, PresenceSet,
    ProfileSet, StatusSet,
};
use iii_chat_protocol::{ChatError, Res};
use serde_json::Value;

use crate::core::Core;
use crate::now_ms;
use crate::personal::{PREFS, Prefs};
use crate::session::{Note, Session, Stage};
use crate::view::PersonStatus;

/// A machine is in use for this long after somebody used one of its pages.
pub const USED_FOR_MS: i64 = 10 * 60 * 1000;
/// While it is, the server hears it again this often, which is well before it would forget.
const SAY_AGAIN_MS: i64 = PRESENT_FOR_MS / 3;
/// How often everything is asked for again: what the server tells can be lost.
const READ_AGAIN_MS: i64 = 60 * 1000;
/// What stands before a status without an emoji.
const SAYS: &str = "💬";

/// What a person says of themselves now, as it is shown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    pub active: bool,
    pub about: About,
}

/// Who is around, as far as this machine knows.
#[derive(Default)]
pub struct Around {
    now: PeopleNow,
    /// Somebody used a page of this machine: until when that counts.
    used_until: i64,
    /// Where this machine is, as its pages say.
    pub zone: String,
    /// What the pages have been told of who is not as [`Seen::default`].
    shown: std::collections::BTreeMap<String, Seen>,
    /// What this connection of the server's heard and said.
    line: Line,
}

#[derive(Default)]
struct Line {
    /// Everything the server had was read, and with it what the person set on their other machines.
    synced: bool,
    read_at: Option<i64>,
    /// Whether it was told that this machine is in use, and when.
    said: Option<(bool, i64)>,
    /// The zone may be another than the server knows.
    zone: bool,
    /// The pause that was compared with what the server knows.
    pause: Option<Option<i64>>,
}

impl Around {
    /// Another connection: the server is asked and told anew. Without one it is not known who is active.
    pub fn connected(&mut self, open: bool) {
        self.line = Line {
            zone: true,
            ..Line::default()
        };
        if !open {
            self.now.active.clear();
        }
    }

    pub fn synced(&mut self) {
        self.line.synced = true;
    }

    fn used(&self, now: i64) -> bool {
        self.used_until > now
    }

    fn names(&self) -> impl Iterator<Item = &String> {
        self.now.active.iter().chain(self.now.about.keys())
    }
}

/// The pause of the preferences, while it lasts.
fn pause(prefs: &Prefs, now: i64) -> Option<i64> {
    prefs.paused_until.filter(|until| *until > now)
}

/// Whether this name is one that the clock here knows.
fn real_zone(zone: &str) -> bool {
    zone.parse::<chrono_tz::Tz>().is_ok()
}

impl Core {
    /// What is seen of somebody at `now`. Of the person themselves this machine knows before the server does.
    pub fn seen(&self, person: &str, now: i64) -> Seen {
        let around = &self.around;
        let mut about = around.now.about.get(person).cloned().unwrap_or_default();
        about = about.at(now);
        if !real_zone(&about.zone) {
            about.zone.clear();
        }
        let mut active = around.now.active.contains(person);
        if person == self.me {
            let prefs = crate::notify::prefs(self);
            active = !prefs.away && (active || around.used(now));
            about.paused_until = pause(&prefs, now);
        }
        Seen { active, about }
    }
}

impl Session {
    /// Somebody used a page of this machine, which is in this time zone.
    pub fn used(&self, zone: Option<&str>, now: i64) -> Res<()> {
        self.need_ready()?;
        {
            let around = &mut self.core().around;
            if let Some(zone) = zone.filter(|zone| real_zone(zone) && **zone != *around.zone) {
                around.zone = zone.to_owned();
                around.line.zone = true;
            }
            around.line.zone |= !around.used(now);
            around.used_until = now + USED_FOR_MS;
        }
        self.look_around(now);
        Ok(())
    }

    /// Changes some of the person's preferences, on all of their machines.
    pub fn set_prefs(&self, change: impl FnOnce(&mut Prefs)) -> Res<Prefs> {
        self.need_ready()?;
        // One at a time: they are one value.
        let _one = self.prefs.lock().unwrap_or_else(|p| p.into_inner());
        let mut prefs = crate::notify::prefs(&self.core());
        change(&mut prefs);
        self.personal().put(PREFS, &prefs)?;
        self.look_around(now_ms());
        Ok(prefs)
    }

    /// What the server said of somebody.
    pub(crate) fn hear_people(&self, event: Event) {
        {
            let mut core = self.core();
            let now = &mut core.around.now;
            match event {
                Event::Presence { people } => {
                    for (person, active) in people {
                        if active {
                            now.active.insert(person);
                        } else {
                            now.active.remove(&person);
                        }
                    }
                }
                Event::Person { people } => now.about.extend(people),
                _ => {}
            }
        }
        self.look_around(now_ms());
    }

    /// Tells the pages of who is not as they were shown last: somebody came or went, a status was set or is over.
    pub fn look_around(&self, now: i64) {
        let changed: Vec<String> = {
            let mut core = self.core();
            let names: BTreeSet<String> = core
                .around
                .names()
                .chain(core.around.shown.keys())
                .chain([&core.me])
                .cloned()
                .collect();
            let changed: Vec<(String, Seen)> = names
                .into_iter()
                .map(|person| (core.seen(&person, now), person))
                .filter(|(seen, person)| {
                    core.around.shown.get(person).cloned().unwrap_or_default() != *seen
                })
                .map(|(seen, person)| (person, seen))
                .collect();
            let shown = &mut core.around.shown;
            let mut names = Vec::new();
            for (person, seen) in changed {
                names.push(person.clone());
                if seen == Seen::default() {
                    shown.remove(&person);
                } else {
                    shown.insert(person, seen);
                }
            }
            names
        };
        if !changed.is_empty() {
            self.note(Note::People { people: changed });
        }
    }

    /// Follows who is around and tells the server of this person what it does not know. Called every second or so, with
    /// or without the server.
    pub async fn follow_people(&self, now: i64) -> Res<()> {
        self.look_around(now);
        if self.stage() != Stage::Ready || !self.online() || !self.server_does(PEOPLE) {
            return Ok(());
        }
        let read = {
            let core = self.core();
            let read_at = core.around.line.read_at;
            read_at.is_none_or(|at| (now - at).abs() >= READ_AGAIN_MS)
        };
        if read {
            let people: PeopleNow = self.ask(PRESENCE_GET, PeopleGet {}).await?;
            let mut core = self.core();
            core.around.now = people;
            core.around.line.read_at = Some(now);
        }
        let presence = {
            let core = self.core();
            let active = core.around.used(now) && !crate::notify::prefs(&core).away;
            match core.around.line.said {
                // It takes nobody for active who did not say so.
                None => active,
                Some((said, at)) => said != active || active && (now - at).abs() >= SAY_AGAIN_MS,
            }
            .then_some(PresenceSet { active })
        };
        if let Some(presence) = presence {
            let active = presence.active;
            self.ask::<Value>(PRESENCE_SET, presence).await?;
            self.core().around.line.said = Some((active, now));
        }
        self.tell_profile(now).await?;
        self.look_around(now);
        Ok(())
    }

    /// Where the person is, and until when they paused their notices.
    async fn tell_profile(&self, now: i64) -> Res<()> {
        let (mut profile, pause) = {
            let core = self.core();
            let known = core.around.now.about.get(&core.me);
            let known = known.cloned().unwrap_or_default().at(now);
            let pause = pause(&crate::notify::prefs(&core), now);
            let Around { zone, line, .. } = &core.around;
            // The person may have set it on another machine, and this one hears of it from the server first: only what
            // changed here, or was read whole, is compared.
            let compare = line.synced && line.pause != Some(pause);
            let moved = line.zone && core.around.used(now) && !zone.is_empty();
            let profile = ProfileSet {
                title: None,
                zone: Some(zone.clone()).filter(|zone| moved && *zone != known.zone),
                paused_until: (compare && known.paused_until != pause)
                    .then(|| pause.unwrap_or_default()),
            };
            (profile, compare.then_some(pause))
        };
        if profile.zone.is_some() || profile.paused_until.is_some() {
            self.say_of_me(profile.clone()).await?;
        }
        let line = &mut self.core().around.line;
        line.zone &= profile.zone.take().is_none();
        if pause.is_some() {
            line.pause = pause;
        }
        Ok(())
    }

    /// Tells the server, and takes it in here without waiting to hear of it.
    async fn say_of_me(&self, set: ProfileSet) -> Res<()> {
        self.ask::<Value>(PERSON_SET_PROFILE, set.clone()).await?;
        self.of_me(|about| {
            about.title = set.title.unwrap_or(std::mem::take(&mut about.title));
            about.zone = set.zone.unwrap_or(std::mem::take(&mut about.zone));
            about.paused_until = set.paused_until.or(about.paused_until);
        });
        Ok(())
    }

    fn of_me(&self, change: impl FnOnce(&mut About)) {
        {
            let mut core = self.core();
            let me = core.me.clone();
            change(core.around.now.about.entry(me).or_default());
        }
        self.look_around(now_ms());
    }

    fn need_people(&self) -> Res<()> {
        self.need_ready()?;
        if !self.server_does(PEOPLE) {
            return Err(ChatError::new(
                "SERVER_OLD",
                "The team's server does not know this yet.",
            ));
        }
        Ok(())
    }
}

/// Says what this person is at, or nothing any more. The server knows it: it shows it to the team.
pub async fn set_status(session: &Session, status: Option<PersonStatus>) -> Res<()> {
    session.need_people()?;
    let status = status.map(|status| Doing {
        emoji: Some(status.emoji.trim())
            .filter(|emoji| !emoji.is_empty())
            .unwrap_or(SAYS)
            .to_owned(),
        text: line(&status.text, usize::MAX),
        until: status.until,
    });
    if let Some(status) = &status {
        if status.text.chars().count() > MAX_STATUS {
            return Err(ChatError::invalid(
                "A status has at most 100 characters. Say it shorter.",
            ));
        }
        status.check()?;
        if status.until.is_some_and(|until| until <= now_ms()) {
            return Err(ChatError::invalid("That time has passed."));
        }
    }
    let set = StatusSet {
        status: status.clone(),
    };
    session.ask::<Value>(PERSON_SET_STATUS, set).await?;
    session.of_me(|about| about.status = status);
    Ok(())
}

/// Says what this person does on the team. Empty takes it away.
pub async fn set_title(session: &Session, title: &str) -> Res<()> {
    session.need_people()?;
    let title = line(title, usize::MAX);
    if title.chars().count() > MAX_JOB {
        return Err(ChatError::invalid(
            "A title has at most 100 characters. Say it shorter.",
        ));
    }
    let set = ProfileSet {
        title: Some(title),
        ..ProfileSet::default()
    };
    set.check()?;
    session.say_of_me(set).await
}
