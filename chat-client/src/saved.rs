//! What a person keeps to come back to: messages they saved, and reminders, of a message or of words of their own.
//!
//! Each is one of the person's own things ([`crate::personal`]), so what is done on one machine is done on all. A
//! reminder of a message has the message's id: two machines that set one at once set the same.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use iii_chat_protocol::{ChatError, Res};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::core::Core;
use crate::now_ms;
use crate::personal::{REMIND, Reminder, SAVED, Saved};
use crate::search::Titles;
use crate::session::{Session, new_id};
use crate::store::Store;
use crate::view::{self, MessageView, PersonRef};
use crate::when::Clock;

/// Words of a reminder are at most this long.
const MAX_WORDS: usize = 1_000;

/// Something to come back to.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LaterView {
    /// The message's id, or that of a reminder without one.
    pub id: String,
    /// Null for a reminder without one, and when `gone` says why it can not be read.
    pub message: Option<MessageView>,
    /// `deleted`, or `left`: this person can not read it any more.
    pub gone: Option<String>,
    /// Who wrote it, also once it is deleted.
    pub person: Option<PersonRef>,
    pub conversation: Option<String>,
    /// The conversation, as it is named, and its kind.
    pub title: Option<String>,
    pub kind: Option<String>,
    /// What a reminder without a message says.
    pub text: Option<String>,
    /// When it was saved. Null: it is only a reminder.
    pub saved: Option<i64>,
    /// When it is due.
    pub reminder: Option<i64>,
    /// The time of the reminder has come.
    pub due: bool,
    pub done: bool,
    /// "Due 9:30", "Tomorrow at 9:00" or "Saved yesterday".
    pub says: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct Later {
    /// What is due first, then by time, then what was saved, the last one first.
    pub items: Vec<LaterView>,
    /// Pass it as `before` for the ones after these. Null: there are no more.
    pub next: Option<String>,
    /// How many are not done, and how many of them are due.
    pub todo: u32,
    pub due: u32,
}

impl Reminder {
    pub fn is_due(&self, now: i64) -> bool {
        !self.done && self.at <= now
    }
}

/// Both parts of one thing to come back to.
#[derive(Default)]
struct Kept {
    saved: Option<Saved>,
    reminder: Option<Reminder>,
}

impl Kept {
    fn done(&self) -> bool {
        let saved = self.saved.as_ref().is_none_or(|s| s.done);
        saved && self.reminder.as_ref().is_none_or(|r| r.done)
    }

    /// Where it stands in its list: the lowest first.
    fn order(&self, now: i64) -> (u8, i64) {
        let open = |at: i64| (u8::from(at > now), at);
        let saved = self.saved.as_ref().map_or(0, |s| s.at);
        match &self.reminder {
            _ if self.done() => (0, -saved.max(self.reminder.as_ref().map_or(0, |r| r.at))),
            Some(reminder) if !reminder.done => open(reminder.at),
            _ => (2, -saved),
        }
    }
}

fn kept(store: &Store) -> Res<BTreeMap<String, Kept>> {
    let mut all: BTreeMap<String, Kept> = BTreeMap::new();
    for (id, saved) in store.personals_as::<Saved>(SAVED)? {
        all.entry(id).or_default().saved = Some(saved);
    }
    for (id, reminder) in store.personals_as::<Reminder>(REMIND)? {
        all.entry(id).or_default().reminder = Some(reminder);
    }
    Ok(all)
}

/// How many reminders wait for the person.
pub fn due(core: &Core, now: i64) -> Res<u32> {
    let all = core.store.personals_as::<Reminder>(REMIND)?;
    Ok(all.values().filter(|r| r.is_due(now)).count() as u32)
}

/// When this person is reminded of a message, if they are.
pub fn reminder_of(core: &Core, message: &str) -> Res<Option<i64>> {
    let reminder: Option<Reminder> = core.store.personal_as(&format!("{REMIND}{message}"))?;
    Ok(reminder.filter(|r| !r.done).map(|r| r.at))
}

fn capital(words: &str) -> String {
    let mut letters = words.chars();
    let first = letters.next().map(char::to_uppercase);
    first.into_iter().flatten().chain(letters).collect()
}

fn says(kept: &Kept, clock: &Clock) -> String {
    match (&kept.reminder, &kept.saved) {
        (Some(r), _) if r.is_due(clock.now) => {
            let words = clock.words(r.at);
            format!("Due {}", words.strip_prefix("today at ").unwrap_or(&words))
        }
        (Some(r), saved) if !r.done || saved.is_none() => capital(&clock.words(r.at)),
        (_, Some(saved)) => format!("Saved {}", clock.date(clock.day_of(saved.at))),
        _ => String::new(),
    }
}

fn shown(
    core: &Core,
    titles: &mut Titles,
    clock: &Clock,
    id: String,
    kept: Kept,
) -> Res<LaterView> {
    let reminder = kept.reminder.as_ref();
    let named = reminder.and_then(|r| r.conversation.clone());
    let of = reminder.and_then(|r| r.message.clone());
    let of = of.or_else(|| kept.saved.is_some().then(|| id.clone()));
    let here = match &of {
        Some(message) => core.store.message(message)?,
        None => None,
    };
    let conversation = here
        .as_ref()
        .map(|m| m.conversation.clone())
        .or(kept.saved.as_ref().map(|s| s.conversation.clone()))
        .or(named);
    let titled = match &conversation {
        Some(id) => titles.of(core, id)?,
        None => None,
    };
    let readable = here.filter(|_| titled.is_some());
    let message = match &readable {
        Some(m) if !m.deleted => view::one(core, &m.conversation, &m.id)?,
        _ => None,
    };
    let gone = match (&message, &titled) {
        (None, Some(_)) if of.is_some() => Some("deleted".to_owned()),
        (None, None) if of.is_some() => Some("left".to_owned()),
        _ => None,
    };
    Ok(LaterView {
        says: says(&kept, clock),
        done: kept.done(),
        text: reminder.and_then(|r| r.text.clone()),
        saved: kept.saved.as_ref().map(|s| s.at),
        reminder: reminder.filter(|r| !r.done || kept.done()).map(|r| r.at),
        due: reminder.is_some_and(|r| r.is_due(clock.now)),
        person: readable.map(|m| view::person_ref(core, &m.person)),
        title: titled.as_ref().map(|t| t.title.clone()),
        kind: titled.map(|t| t.kind),
        conversation,
        message,
        gone,
        id,
    })
}

/// What the person keeps, or with `done` what they are done with.
pub fn list(
    core: &Core,
    clock: &Clock,
    done: bool,
    after: Option<&str>,
    limit: usize,
) -> Res<Later> {
    let mut all: Vec<(String, Kept)> = kept(&core.store)?.into_iter().collect();
    let is_due = |kept: &Kept| kept.reminder.as_ref().is_some_and(|r| r.is_due(clock.now));
    let mut answer = Later {
        todo: all.iter().filter(|(_, kept)| !kept.done()).count() as u32,
        due: all.iter().filter(|(_, kept)| is_due(kept)).count() as u32,
        ..Later::default()
    };
    all.retain(|(_, kept)| kept.done() == done);
    all.sort_by_cached_key(|(id, kept)| (kept.order(clock.now), Reverse(id.clone())));
    let begin = after.and_then(|id| all.iter().position(|(other, _)| other == id));
    let begin = begin.map_or(0, |at| at + 1);
    if all.len() > begin + limit {
        answer.next = Some(all[begin + limit - 1].0.clone());
    }
    let mut titles = Titles::default();
    for (id, kept) in all.into_iter().skip(begin).take(limit) {
        answer
            .items
            .push(shown(core, &mut titles, clock, id, kept)?);
    }
    Ok(answer)
}

/// One of them, as it is now.
pub fn one(core: &Core, clock: &Clock, id: &str) -> Res<Option<LaterView>> {
    let kept = Kept {
        saved: core.store.personal_as(&format!("{SAVED}{id}"))?,
        reminder: core.store.personal_as(&format!("{REMIND}{id}"))?,
    };
    if kept.saved.is_none() && kept.reminder.is_none() {
        return Ok(None);
    }
    shown(core, &mut Titles::default(), clock, id.to_owned(), kept).map(Some)
}

impl Session {
    /// Keeps a message for later. `at`: when that was, for one that is brought back.
    pub fn save(&self, message: &str, at: Option<i64>) -> Res<()> {
        let conversation = self.known_message(message)?;
        let saved = Saved {
            conversation,
            at: at.unwrap_or_else(now_ms),
            done: false,
        };
        self.personal().put(&format!("{SAVED}{message}"), &saved)
    }

    fn known_message(&self, id: &str) -> Res<String> {
        let found = self.core().store.message(id)?;
        let found = found.filter(|m| m.change.is_none());
        found
            .map(|m| m.conversation)
            .ok_or_else(|| ChatError::new("NOT_FOUND", "There is no such message here."))
    }

    /// Marks what is kept under an id as done, or not: the message and its reminder.
    pub fn done_with(&self, id: &str, done: bool) -> Res<()> {
        let (saved, reminder) = (format!("{SAVED}{id}"), format!("{REMIND}{id}"));
        let (is_saved, is_reminder): (Option<Saved>, Option<Reminder>) = {
            let core = self.core();
            (
                core.store.personal_as(&saved)?,
                core.store.personal_as(&reminder)?,
            )
        };
        if is_saved.is_none() && is_reminder.is_none() {
            return Err(ChatError::new(
                "NOT_FOUND",
                "There is no such thing in Later.",
            ));
        }
        if let Some(it) = is_saved {
            self.personal().put(&saved, &Saved { done, ..it })?;
        }
        if let Some(it) = is_reminder {
            self.personal().put(&reminder, &Reminder { done, ..it })?;
        }
        Ok(())
    }

    /// Takes a message and its reminder, or a reminder alone, out of what is kept.
    pub fn no_longer_later(&self, id: &str) -> Res<()> {
        self.personal().set(&format!("{SAVED}{id}"), None)?;
        self.forget_reminder(id)
    }

    pub fn forget_reminder(&self, id: &str) -> Res<()> {
        self.personal().set(&format!("{REMIND}{id}"), None)
    }

    /// Reminds the person at a time, of a message or of words. Answers under which id. `id`: that of one without a
    /// message that is changed or brought back.
    pub fn remind(&self, mut reminder: Reminder, id: Option<String>) -> Res<String> {
        let id = match &reminder.message {
            Some(message) => {
                reminder.conversation = Some(self.known_message(message)?);
                message.clone()
            }
            None => {
                let words = reminder.text.as_deref().unwrap_or_default().trim();
                if words.is_empty() {
                    return Err(ChatError::invalid(
                        "a reminder is of a message, or says something",
                    ));
                }
                if words.chars().count() > MAX_WORDS {
                    return Err(ChatError::invalid(format!(
                        "a reminder has at most {MAX_WORDS} letters"
                    )));
                }
                reminder.text = Some(words.to_owned());
                match id {
                    Some(id) => {
                        iii_chat_protocol::check_id(&id)?;
                        id
                    }
                    None => new_id(),
                }
            }
        };
        reminder.done = false;
        self.personal().put(&format!("{REMIND}{id}"), &reminder)?;
        Ok(id)
    }
}
