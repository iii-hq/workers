//! The list a palette shows for what is typed: which rows, in which groups, in
//! which order.

use std::collections::{BTreeMap, HashMap, HashSet};

use schemars::JsonSchema;
use serde::Serialize;

use crate::rank::Typed;
use crate::row::{GroupId, Kind, Row};

/// With nothing typed: how many of what was picked last, and how many of each
/// kind there may be a great number of.
const RECENT: usize = 10;
const GLIMPSE: usize = 8;

/// What was typed, and what of it is a mode: the first character may be one, as
/// in the ADE.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    /// The kinds asked for; `None` is everything.
    kinds: Option<Vec<Kind>>,
}

impl Query {
    pub fn read(typed: &str, kinds: Option<Vec<Kind>>) -> Self {
        // With kinds chosen the text is only text: a path begins with `/`.
        let first = typed.chars().next().filter(|_| kinds.is_none());
        let mode: Option<&[Kind]> = match first {
            Some('>' | '/') => Some(&[Kind::Command, Kind::Action]),
            Some('#') => Some(&[Kind::File]),
            Some('@') => Some(&[Kind::Chat]),
            _ => None,
        };
        match mode {
            // Each of the modes is one byte.
            Some(kinds) => Self {
                text: typed[1..].trim().to_string(),
                kinds: Some(kinds.to_vec()),
            },
            None => Self {
                text: typed.trim().to_string(),
                kinds,
            },
        }
    }

    /// The palette as it opens: nothing typed, nothing chosen.
    pub fn opens(&self) -> bool {
        self.text.is_empty() && self.kinds.is_none()
    }

    fn takes(&self, kind: Kind) -> bool {
        match &self.kinds {
            Some(kinds) => kinds.contains(&kind),
            // There are hundreds of functions: they are asked for by name of
            // kind. Workers have to be typed.
            None if self.text.is_empty() => !matches!(kind, Kind::Function | Kind::Worker),
            None => kind != Kind::Function,
        }
    }

    /// How many rows of `kind` are listed.
    fn room(&self, kind: Kind, limit: usize) -> usize {
        let many = matches!(kind, Kind::Workspace | Kind::Chat | Kind::File | Kind::Item);
        match self.opens() && many {
            true => limit.min(GLIMPSE),
            false => limit,
        }
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Group {
    pub id: GroupId,
    /// The head to show over it.
    pub title: &'static str,
    pub rows: Vec<Row>,
}

impl Group {
    fn new(id: GroupId, rows: Vec<Row>) -> Self {
        Self {
            id,
            title: id.title(),
            rows,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct List {
    pub groups: Vec<Group>,
    /// How many rows of each kind match, those that are not listed too.
    pub counts: BTreeMap<Kind, usize>,
}

/// Lists `rows` for `query`: the caller's first, then what was found here, each
/// kind in the order it came. `said` are the chats found by what was said in
/// them, the best first. `recent` are the ids of what was picked, the last one
/// first.
pub fn list(
    query: &Query,
    rows: Vec<Row>,
    said: Vec<Row>,
    recent: &[String],
    limit: usize,
) -> List {
    let typed = Typed::new(&query.text);
    let mut seen = HashSet::new();
    let rows = rows.into_iter().filter(|row| seen.insert(row.id.clone()));
    let mut matched: Vec<(f32, Row)> = rows
        .filter_map(|mut row| {
            if typed.is_empty() {
                return Some((0.0, row));
            }
            let score = typed.score(&row)?;
            row.title_ranges = typed.ranges(&row.title, row.kind);
            Some((score, row))
        })
        .collect();
    // Stable: of two that match as well, the one that came first.
    matched.sort_by(|(a, one), (b, other)| one.kind.cmp(&other.kind).then(b.total_cmp(a)));
    // Before the chats found by what was said: a row does not leave its group
    // when they come.
    let best = best(&matched, query);
    add_said(&mut matched, said);

    let mut counts = BTreeMap::new();
    for (_, row) in &matched {
        *counts.entry(row.kind).or_default() += 1;
    }

    let mut groups = Vec::new();
    if query.opens() {
        let picked = take_recent(&mut matched, recent, limit);
        groups.extend(some(GroupId::Recent, picked));
    } else {
        matched.retain(|(_, row)| query.takes(row.kind));
        let best = best.filter(|_| limit > 0);
        let at = best.and_then(|id| matched.iter().position(|(_, row)| row.id == id));
        let best = at.map(|at| matched.remove(at).1);
        groups.extend(some(GroupId::Best, best.into_iter().collect()));
    }
    for kind in Kind::ORDER.into_iter().filter(|kind| query.takes(*kind)) {
        let room = query.room(kind, limit);
        let of = matched.iter().filter(|(_, row)| row.kind == kind);
        let rows = of.map(|(_, row)| row.clone()).take(room).collect();
        groups.extend(some(kind.into(), rows));
    }
    List { groups, counts }
}

fn some(id: GroupId, rows: Vec<Row>) -> Option<Group> {
    (!rows.is_empty()).then(|| Group::new(id, rows))
}

/// A chat found by its title too says the message it was found by, and stays
/// where it is: this answer comes after the first, and what is under the
/// pointer does not move. The others go after the chats there are.
fn add_said(matched: &mut Vec<(f32, Row)>, said: Vec<Row>) {
    let places = matched.iter().enumerate();
    let places: HashMap<String, usize> =
        places.map(|(at, (_, row))| (row.id.clone(), at)).collect();
    let mut others = Vec::new();
    for row in said {
        match places.get(&row.id) {
            Some(at) => matched[*at].1.snippet = row.snippet,
            None => others.push((0.0, row)),
        }
    }
    let after = matched.partition_point(|(_, row)| row.kind <= Kind::Chat);
    matched.splice(after..after, others);
}

/// Takes out what was picked last and is offered now.
fn take_recent(matched: &mut Vec<(f32, Row)>, recent: &[String], limit: usize) -> Vec<Row> {
    let mut picked = Vec::new();
    for id in recent {
        if picked.len() == RECENT.min(limit) {
            break;
        }
        if let Some(at) = matched.iter().position(|(_, row)| row.id == *id) {
            picked.push(matched.remove(at).1);
        }
    }
    picked
}

/// The row that matched best, unless it leads the first group already.
fn best(matched: &[(f32, Row)], query: &Query) -> Option<String> {
    let mut rows = matched.iter().filter(|(_, row)| query.takes(row.kind));
    let first = rows.next()?;
    let mut best = first;
    for row in rows {
        // Of two that match as well, the one in the first group.
        if row.0 > best.0 {
            best = row;
        }
    }
    (best.1.id != first.1.id).then(|| best.1.id.clone())
}
