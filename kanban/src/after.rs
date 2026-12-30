//! A ticket that comes after others (`after_ids`). It is said, and nothing
//! more: the dispatch, the agents, the pace and the order of anything are what
//! they are without it.
//!
//! Nobody is told of KAN-67 when KAN-58, the one it comes after, is done,
//! renamed, deleted or restored: KAN-67 isn't written, and the event of KAN-58
//! has all there is to know. So that a reader can set that event against what
//! it has, each row says in `after_ids` which tickets it comes after, a
//! deleted one too.

use std::collections::{HashMap, HashSet, VecDeque};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::board::{change, key_number, resolve_id, trimmed};
use crate::stages::{Stage, Stages};
use crate::store::{Board, Change, Ticket};

/// Tickets that one comes after, at most.
pub const MAX_AFTER: usize = 10;
/// Tickets waiting for one that `kanban::ticket::get` answers, at most.
pub const MAX_WAITED_BY: usize = 50;
/// Keys that a refusal names of the tickets in between.
const MAX_BETWEEN: usize = 3;

/// Another ticket: one that this one comes after, or one that waits for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Tied {
    pub id: String,
    pub key: String,
    pub title: String,
    /// Nobody waits for it any more: its column means done or canceled.
    pub done: bool,
    /// Column id. Only with a whole ticket, as `stage`: a card and a milestone's tickets don't have them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// What its column means.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
}

impl Tied {
    fn of(ticket: &Ticket, stages: &Stages) -> Self {
        let stage = stages.of(&ticket.status);
        Self {
            id: ticket.id.clone(),
            key: ticket.key.clone(),
            title: ticket.title.clone(),
            done: !stage.is_open(),
            status: Some(ticket.status.clone()),
            stage: Some(stage),
        }
    }

    /// As a card has it.
    pub fn short(self) -> Self {
        Self {
            status: None,
            stage: None,
            ..self
        }
    }
}

fn is_live(ticket: &&Ticket) -> bool {
    ticket.deleted_at.is_none()
}

/// The tickets `ticket` comes after, in the order they were set, without the
/// deleted ones. A board edited by hand may name one twice, one that isn't
/// there, or the ticket itself.
pub fn after(board: &Board, ticket: &Ticket, stages: &Stages) -> Vec<Tied> {
    if ticket.after_ids.is_empty() {
        return Vec::new();
    }
    let mut seen = HashSet::from([ticket.id.as_str()]);
    ticket
        .after_ids
        .iter()
        .filter(|id| seen.insert(id))
        .filter_map(|id| board.tickets.get(id))
        .filter(is_live)
        .map(|before| Tied::of(before, stages))
        .collect()
}

/// The live tickets that come after `ticket`, by number: the first
/// [`MAX_WAITED_BY`], and how many there are.
pub fn waited_by(board: &Board, ticket: &Ticket, stages: &Stages) -> (Vec<Tied>, usize) {
    let mut waiting: Vec<&Ticket> = board
        .tickets
        .values()
        .filter(|other| other.after_ids.contains(&ticket.id) && other.id != ticket.id)
        .filter(is_live)
        .collect();
    waiting.sort_by_key(|other| key_number(other));
    let total = waiting.len();
    let first = waiting.into_iter().take(MAX_WAITED_BY);
    (first.map(|other| Tied::of(other, stages)).collect(), total)
}

/// How `from` comes after `to` through the live tickets: the ids in between,
/// the shortest way; `None` when it doesn't. Each ticket is looked at once, so
/// a circle in a board edited by hand ends too.
fn between<'a>(board: &'a Board, from: &'a str, to: &str) -> Option<Vec<&'a str>> {
    let mut came_from: HashMap<&str, &str> = HashMap::from([(from, from)]);
    let mut next = VecDeque::from([from]);
    while let Some(id) = next.pop_front() {
        let Some(ticket) = board.tickets.get(id).filter(is_live) else {
            continue;
        };
        for before in &ticket.after_ids {
            if before == to {
                let mut way = Vec::new();
                let mut at = id;
                while at != from {
                    way.push(at);
                    at = came_from[at];
                }
                way.reverse();
                return Some(way);
            }
            if !came_from.contains_key(before.as_str()) {
                came_from.insert(before, id);
                next.push_back(before);
            }
        }
    }
    None
}

/// `KAN-60, KAN-61 and 4 more`.
fn some(board: &Board, ids: &[&str]) -> String {
    let named: Vec<&str> = ids
        .iter()
        .take(MAX_BETWEEN)
        .map(|id| board.tickets.get(*id).map_or(*id, |t| t.key.as_str()))
        .collect();
    match ids.len() - named.len() {
        0 => named.join(", "),
        more => format!("{} and {more} more", named.join(", ")),
    }
}

/// Why the ticket `id` (none while it is being made) can't come after `before`.
fn check(board: &Board, who: &str, id: Option<&str>, before: &str) -> Result<(), String> {
    if id == Some(before) {
        return Err(format!("{who} can't come after itself"));
    }
    let ticket = &board.tickets[before];
    let key = &ticket.key;
    if ticket.deleted_at.is_some() {
        return Err(format!("{who} can't come after {key}: it is deleted"));
    }
    match id.and_then(|id| between(board, before, id)).as_deref() {
        None => Ok(()),
        Some([]) => Err(format!(
            "{who} can't come after {key}: {key} already comes after {who}"
        )),
        Some(way) => Err(format!(
            "{who} can't come after {key}: {key} already comes after {who}, through {}",
            some(board, way)
        )),
    }
}

/// What a write asks of the list, by key or id: the whole of it, then the ones
/// to take away, then the ones to add, as with the milestones.
#[derive(Debug, Clone, Copy, Default)]
pub struct Asked<'a> {
    pub set: Option<&'a [String]>,
    pub remove: &'a [String],
    pub add: &'a [String],
}

/// The ids of the tickets that `asked` puts before a ticket, without touching
/// the board. `who` is the ticket as a refusal names it, `current` the ids it
/// has. What stays keeps its place, and what is added goes last.
pub fn set(
    board: &Board,
    who: &str,
    id: Option<&str>,
    current: &[String],
    asked: &Asked<'_>,
) -> Result<Vec<String>, String> {
    let mut ids = current.to_vec();
    if let Some(wanted) = asked.set {
        ids.clear();
        enter(board, who, id, current, &mut ids, wanted)?;
        ids = with_unseen(board, current, ids);
    }
    leave(board, who, current, &mut ids, asked.remove)?;
    enter(board, who, id, current, &mut ids, asked.add)?;
    Ok(ids)
}

/// The ids that `wanted` (keys or ids) names, each once. An id that only
/// `current` still knows, its ticket gone from the file, is one too. `said`
/// begins the refusal of what names no ticket: `KAN-67 can't come after`.
fn named<'a>(
    board: &'a Board,
    said: String,
    current: &'a [String],
    wanted: &'a [String],
) -> impl Iterator<Item = Result<String, String>> + 'a {
    let mut asked = HashSet::new();
    wanted.iter().filter_map(move |reference| {
        // Left out, a blank one alone would read as `[]` and empty the list.
        let Some(reference) = trimmed(Some(reference)) else {
            return Some(Err(format!("{said} a ticket without a key")));
        };
        if !asked.insert(reference.to_lowercase()) {
            return None;
        }
        let found = match resolve_id(board, &reference) {
            None if !current.contains(&reference) => {
                return Some(Err(format!("{said} {reference}: there is no such ticket")));
            }
            found => found.unwrap_or(reference),
        };
        Some(Ok(found))
    })
}

/// Take the tickets `wanted` names out of `ids`. One that is deleted goes too,
/// and one that isn't there is fine: whoever asks may have read the list before
/// another write took it out.
fn leave(
    board: &Board,
    who: &str,
    current: &[String],
    ids: &mut Vec<String>,
    wanted: &[String],
) -> Result<(), String> {
    for gone in named(board, format!("{who} doesn't come after"), current, wanted) {
        let gone = gone?;
        ids.retain(|id| *id != gone);
    }
    Ok(())
}

/// Put the tickets `wanted` names at the end of `ids`, those not there yet.
///
/// One that the ticket has already (`current`) is not checked again: what a
/// hand wrote, or what was deleted since, stands in nobody's way.
fn enter(
    board: &Board,
    who: &str,
    id: Option<&str>,
    current: &[String],
    ids: &mut Vec<String>,
    wanted: &[String],
) -> Result<(), String> {
    let mut added = false;
    for found in named(board, format!("{who} can't come after"), current, wanted) {
        let found = found?;
        if ids.contains(&found) {
            continue;
        }
        if !current.contains(&found) {
            check(board, who, id, &found)?;
            added = true;
        }
        ids.push(found);
        // The ones a person sees: a deleted one takes no place.
        let seen = |ids: &[String]| ids.iter().filter(|id| is_seen(board, id)).count();
        if added && seen(ids) > MAX_AFTER {
            return Err(format!(
                "{who} can't come after more than {MAX_AFTER} tickets"
            ));
        }
    }
    Ok(())
}

fn is_seen(board: &Board, id: &str) -> bool {
    board.tickets.get(id).filter(is_live).is_some()
}

/// A whole list, `named`, with the deleted ones of `current` that it doesn't
/// name: nobody saw them to leave them out. Only an empty list takes them away.
fn with_unseen(board: &Board, current: &[String], named: Vec<String>) -> Vec<String> {
    let unseen = |id: &&String| !is_seen(board, id) && !named.contains(id);
    if named.is_empty() || !current.iter().any(|id| unseen(&id)) {
        return named;
    }
    if current.iter().filter(|id| !unseen(id)).eq(&named) {
        return current.to_vec();
    }
    let unseen = current.iter().filter(unseen);
    unseen.chain(&named).cloned().collect()
}

/// The line of the activity for a ticket that came after `from` and comes after
/// `to`: their keys, as labels are told.
pub fn told(board: &Board, from: &[String], to: &[String]) -> Change {
    let keys = |ids: &[String]| -> Value {
        let key = |id: &String| {
            let ticket = board.tickets.get(id);
            ticket.map_or_else(|| id.clone(), |ticket| ticket.key.clone())
        };
        json!(ids.iter().map(key).collect::<Vec<_>>())
    };
    change("after", keys(from), keys(to))
}

/// What a ticket that comes back, or in from another board, may come after:
/// without the ones that were put after it meanwhile, which would close a circle.
pub fn restored(board: &Board, ticket: &Ticket) -> Vec<String> {
    let follows = |before: &String| between(board, before, &ticket.id).is_some();
    let ids = ticket.after_ids.iter();
    ids.filter(|before| !follows(before)).cloned().collect()
}
