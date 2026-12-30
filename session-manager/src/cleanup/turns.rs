//! Where the person's last turns start.
//!
//! A chat's index has no turns, only messages, and not every user message
//! starts one: the harness writes messages of its own as user messages, a
//! message can be sent into a running turn, and a notification is one too. The
//! id says which can be the person's ([`may_be_persons`]). The rest is in the
//! entries' `origin`, which the index does not have. So [`turn_boundaries`]
//! names the few places to look at, and [`TurnBoundary::starts_turn`] decides
//! on the entries read from there.

use crate::store::EntrySummary;
use crate::types::{Role, SessionEntry};

/// What the harness names a message that was sent with a key, as the apps of
/// a person do.
const KEYED: &str = "e_idem_";
/// The keys of the harness's own sends about a question card: its answer, or
/// the default one when nobody answered (`ask:`), and the notice that it
/// expired (`ask-expiry:`).
const CARD_KEYS: [&str; 2] = ["ask~3A", "ask-expiry~3A"];

/// Whether the id allows that a person wrote the message. Of any other user
/// message (a side chat's summary, one of a script that sends no key, a copy in
/// a fork) nobody can tell, so it starts no turn and more is kept.
fn may_be_persons(entry_id: &str) -> bool {
    entry_id
        .strip_prefix(KEYED)
        .is_some_and(|key| !CARD_KEYS.iter().any(|card| key.starts_with(card)))
}

/// The user messages between two answers, if one may be the person's.
#[derive(Debug, PartialEq, Eq)]
pub struct TurnBoundary {
    /// Path position of the first of them.
    pub position: usize,
    /// Those that [`may_be_persons`].
    messages: Vec<String>,
    /// The answers around them; none before a chat's first message, and none
    /// after one nobody replied to.
    before: Option<String>,
    after: Option<String>,
}

/// Every place on `path` where a turn of the person's may start, newest
/// first.
pub fn turn_boundaries(path: &[&EntrySummary]) -> Vec<TurnBoundary> {
    let mut found = Vec::new();
    let mut before = None;
    let mut open: Option<TurnBoundary> = None;
    for (position, entry) in path.iter().enumerate() {
        let id = || entry.id.to_string();
        if entry.role == Some(Role::Assistant) {
            if let Some(boundary) = open.take() {
                let after = Some(id());
                found.push(TurnBoundary { after, ..boundary });
            }
            before = Some(id());
        } else if entry.role == Some(Role::User) && !entry.run_member {
            let boundary = open.get_or_insert_with(|| TurnBoundary {
                position,
                messages: Vec::new(),
                before: before.clone(),
                after: None,
            });
            if may_be_persons(&entry.id) {
                boundary.messages.push(id());
            }
        }
    }
    found.extend(open);
    found.retain(|boundary| !boundary.messages.is_empty());
    found.reverse();
    found
}

impl TurnBoundary {
    /// The entries [`Self::starts_turn`] has to see.
    pub fn entry_ids(&self) -> Vec<String> {
        let answers = self.before.iter().chain(&self.after);
        self.messages.iter().chain(answers).cloned().collect()
    }

    /// Whether a turn of the person's starts here.
    ///
    /// One of the messages has to be the person's. Those have no origin; a
    /// nudge and a message an ACP agent took in while it worked have one. And
    /// the answers around them have to be of two turns: a message sent into a
    /// running turn is followed by an answer of the same one. If an answer
    /// does not say its turn this is no start, so that more is kept, not less.
    ///
    /// What another chat or a script sends with `harness::send` and a key looks
    /// like the person's, and counts as such.
    pub fn starts_turn(&self, entries: &[SessionEntry]) -> bool {
        let find = |id: &String| entries.iter().find(|entry| entry.id() == id);
        let persons = |id: &String| find(id).is_some_and(|entry| entry.origin().is_none());
        if !self.messages.iter().any(persons) {
            return false;
        }
        let (Some(before), Some(after)) = (&self.before, &self.after) else {
            return true;
        };
        let turn = |id: &String| find(id)?.origin()?.get("turn_id")?.as_str();
        match (turn(before), turn(after)) {
            (Some(before), Some(after)) => before != after,
            _ => false,
        }
    }
}
