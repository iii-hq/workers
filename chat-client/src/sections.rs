//! The parts a person makes of their list of conversations, and what they have on top of it.
//!
//! Each section is one of the person's own values ([`crate::personal`]) with the ids of what is in it. Two machines
//! can change two of them at once, so a conversation may stand in two for a while: the list shows it in the first
//! ([`crate::view`]), and the next move takes it out of all others.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use iii_chat_protocol::entry::line;
use iii_chat_protocol::{ChatError, Res};
use serde_json::Value;

use crate::personal::{SECTION, STAR, Section};
use crate::session::{Session, new_id};

pub const MAX_SECTIONS: usize = 50;
pub const MAX_NAME: usize = 60;

/// Two calls at once would each write what the other one did not know of.
static ONE: Mutex<()> = Mutex::new(());

/// What to change of a section, or of the one that is made when there is none yet.
#[derive(Debug, Default)]
pub struct Change {
    /// Its id. None makes a new one, for which there must be a name.
    pub section: Option<String>,
    pub name: Option<String>,
    /// How many sections stand before it.
    pub place: Option<usize>,
    /// Conversations that go into it, out of the section they were in.
    pub add: Vec<String>,
    /// Conversations that go out of whatever section they are in.
    pub take: Vec<String>,
}

impl Change {
    fn only_takes(&self) -> bool {
        !self.take.is_empty() && self.add.is_empty() && self.place.is_none()
    }
}

type Sections = BTreeMap<String, Section>;

impl Session {
    /// Keeps a conversation on top of the person's list, or no longer.
    pub fn star(&self, conversation: &str, starred: bool) -> Res<()> {
        let key = format!("{STAR}{conversation}");
        self.personal()
            .set(&key, starred.then_some(Value::Bool(true)))
    }

    /// Makes or changes a section. Answers its id; none when conversations were only taken out.
    pub fn set_section(&self, change: &Change) -> Res<Option<String>> {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let before: Sections = self.core().store.personals_as(SECTION)?;
        let mut now = before.clone();
        let id = apply(&mut now, change)?;
        let changed = now.iter().filter(|(id, s)| before.get(*id) != Some(s));
        // What a conversation goes into is written first: stopped halfway it is in two sections and not in none.
        let (first, rest): (Vec<_>, Vec<_>) =
            changed.partition(|(own, _)| Some(*own) == id.as_ref());
        for (id, section) in first.into_iter().chain(rest) {
            self.personal().put(&format!("{SECTION}{id}"), section)?;
        }
        // On top of the list it would not be seen where the person just put it.
        for moved in change.add.iter().chain(&change.take) {
            self.star(moved, false)?;
        }
        Ok(id)
    }

    /// Takes a section away. What was in it stands where it stood before.
    pub fn remove_section(&self, id: &str) -> Res<()> {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        self.personal().set(&format!("{SECTION}{id}"), None)
    }
}

fn apply(all: &mut Sections, change: &Change) -> Res<Option<String>> {
    let id = match (&change.section, &change.name) {
        (Some(id), _) if all.contains_key(id) => Some(id.clone()),
        (Some(_), _) => {
            return Err(ChatError::new(
                "NOT_FOUND",
                "There is no such section any more.",
            ));
        }
        (None, Some(_)) => Some(make(all)?),
        (None, None) if change.only_takes() => None,
        (None, None) => return Err(ChatError::invalid("A section needs a name.")),
    };
    if let (Some(id), Some(name)) = (&id, &change.name) {
        let name = name_of(all, id, name)?;
        all.get_mut(id).expect("it is there").name = name;
    }
    let moved = |c: &String| change.add.contains(c) || change.take.contains(c);
    for section in all.values_mut() {
        section.conversations.retain(|c| !moved(c));
    }
    if let Some(section) = id.as_ref().and_then(|id| all.get_mut(id)) {
        for conversation in &change.add {
            if !section.conversations.contains(conversation) {
                section.conversations.push(conversation.clone());
            }
        }
    }
    if let (Some(id), Some(place)) = (&id, change.place) {
        put_at(all, id, place);
    }
    Ok(id)
}

/// An empty section after all others.
fn make(all: &mut Sections) -> Res<String> {
    if all.len() >= MAX_SECTIONS {
        return Err(ChatError::invalid("There are 50 sections already."));
    }
    let id = new_id();
    let last = all.values().map(|s| s.order).max();
    let section = Section {
        order: last.map_or(0, |order| order.saturating_add(1)),
        ..Section::default()
    };
    all.insert(id.clone(), section);
    Ok(id)
}

fn name_of(all: &Sections, id: &str, typed: &str) -> Res<String> {
    let name = line(typed, MAX_NAME);
    if name.is_empty() {
        return Err(ChatError::invalid("A section needs a name."));
    }
    let same = |other: &Section| other.name.to_lowercase() == name.to_lowercase();
    if all
        .iter()
        .any(|(other, section)| other != id && same(section))
    {
        return Err(ChatError::invalid(format!(
            "There is a section called {name} already."
        )));
    }
    Ok(name)
}

/// The ids in the order the list shows them.
pub fn in_order(all: &Sections) -> Vec<&String> {
    let mut ids: Vec<&String> = all.keys().collect();
    // The keys are in order already, which decides between two that were made at once.
    ids.sort_by_key(|id| all[*id].order);
    ids
}

fn put_at(all: &mut Sections, id: &str, place: usize) {
    let mut ids: Vec<String> = in_order(all).into_iter().cloned().collect();
    ids.retain(|other| other != id);
    ids.insert(place.min(ids.len()), id.to_owned());
    for (order, id) in (0..).zip(&ids) {
        all.get_mut(id).expect("it is there").order = order;
    }
}
