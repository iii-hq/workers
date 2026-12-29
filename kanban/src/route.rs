//! Which of the two boards a call is about: the one of this machine, or its
//! team's ([`crate::remote`]).
//!
//! A `board` in the call decides. Without one, the ticket, project or release
//! it names does: what this machine's board has is meant there, and anything
//! else on the team's. Keys never collide, because the two boards have to use
//! different prefixes. A call that names nothing is about this machine's
//! board, except the lists people and agents look things up in, which answer
//! both ([`MERGED`]).

use std::sync::Arc;

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use crate::board;
use crate::events::{BOARD_KEY, TEAM};
use crate::functions::{Ctx, invalid_request};
use crate::inbox::{self, Notice};
use crate::mentions;
use crate::remote::Link;
use crate::store::{Board, Milestone};
use crate::team::coded;

/// The code of a call for a team board this machine has not joined.
pub const NO_TEAM_BOARD: &str = "NO_TEAM_BOARD";
/// The code of a write that names things of both boards.
pub const DIFFERENT_BOARDS: &str = "DIFFERENT_BOARDS";

pub const LOOKUP_FN: &str = "kanban::ticket::lookup";
const INBOX_FN: &str = "kanban::inbox::list";
const INBOX_READ_FN: &str = "kanban::inbox::read";

/// The functions that answer for both boards when the call names nothing, and
/// the field their rows are in.
const MERGED: [(&str, &str); 10] = [
    ("kanban::project::list", "projects"),
    ("kanban::release::list", "releases"),
    ("kanban::milestone::list", "milestones"),
    ("kanban::sessions::links", "links"),
    (mentions::SEARCH_FN, "items"),
    (mentions::PROJECT_SEARCH_FN, "items"),
    (mentions::MILESTONE_SEARCH_FN, "items"),
    (LOOKUP_FN, "tickets"),
    (INBOX_FN, "notices"),
    (INBOX_READ_FN, ""),
];
/// The functions that are about the team when there is one.
const OF_THE_TEAM: [&str; 3] = [
    "kanban::member::list",
    "kanban::member::invite",
    "kanban::member::remove",
];

pub enum Place {
    Here,
    /// The payload as the server gets it.
    Team(Arc<Link>, Value),
    Both(Arc<Link>, Value),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Ticket,
    Project,
    Release,
    Milestone,
}

/// A thing a call names, and where in it.
struct Named {
    kind: Kind,
    field: &'static str,
    /// Its place, in a field that is a list.
    at: usize,
    name: String,
}

/// The fields that say which tickets one comes after.
const AFTER: [&str; 3] = ["after", "add_after", REMOVE_AFTER];
const REMOVE_AFTER: &str = "remove_after";

/// What a call names, tickets first. A milestone is looked for in what else is
/// named: only alone it says which board.
fn references(function_id: &str, payload: &Value) -> Vec<Named> {
    let of = |id: &str| function_id.starts_with(id);
    let own = if of("kanban::project::") || of("kanban::mention::project::") {
        Kind::Project
    } else if of("kanban::release::") {
        Kind::Release
    } else if of("kanban::mention::milestone::") {
        Kind::Milestone
    } else if of("kanban::label::") {
        match payload["into"].as_str() {
            Some("project") => Kind::Project,
            Some("milestone") => Kind::Milestone,
            _ => Kind::Release,
        }
    } else {
        Kind::Ticket
    };
    let mut fields = vec![(own, "id"), (Kind::Ticket, "ticket_id")];
    // On a comment, `parent_id` is a comment.
    if !of("kanban::comment::") {
        fields.extend([(Kind::Ticket, "parent"), (Kind::Ticket, "parent_id")]);
    }
    fields.extend([
        (Kind::Project, "project"),
        (Kind::Project, "project_id"),
        (Kind::Release, "release"),
        (Kind::Release, "release_id"),
    ]);
    fields.extend(AFTER.map(|field| (Kind::Ticket, field)));
    let (milestones, rest): (Vec<_>, Vec<_>) = fields
        .into_iter()
        .chain(["milestone", "milestone_id"].map(|field| (Kind::Milestone, field)))
        .chain(["milestones", "add_milestones"].map(|field| (Kind::Milestone, field)))
        .flat_map(|(kind, field)| {
            let names = match payload.get(field) {
                // One of a list of milestones is enough: they are all of one project.
                Some(Value::Array(names)) if AFTER.contains(&field) => &names[..],
                Some(Value::Array(names)) => &names[..names.len().min(1)],
                Some(name) => std::slice::from_ref(name),
                None => &[],
            };
            names.iter().enumerate().filter_map(move |(at, name)| {
                let name = name.as_str()?.trim().to_string();
                (!name.is_empty()).then_some(Named {
                    kind,
                    field,
                    at,
                    name,
                })
            })
        })
        .partition(|named| named.kind == Kind::Milestone);
    if rest.is_empty() { milestones } else { rest }
}

#[derive(Debug, PartialEq, Eq)]
enum Spot {
    Here,
    /// How the team's board finds it.
    There(String),
}

/// The key prefixes in use on each board, which have none in common.
pub struct Prefixes {
    ours: Vec<String>,
    theirs: Vec<String>,
}

impl Prefixes {
    pub fn of(ctx: &Ctx, board: &Board) -> Self {
        Self {
            ours: board::key_prefixes(board, &ctx.store.config().id_prefix),
            theirs: ctx
                .remote
                .link()
                .map(|link| link.key_prefixes())
                .unwrap_or_default(),
        }
    }
}

fn is_key(prefixes: &[String], named: &str) -> bool {
    named.rsplit_once('-').is_some_and(|(prefix, number)| {
        number.chars().all(|c| c.is_ascii_digit())
            && prefixes.iter().any(|own| own.eq_ignore_ascii_case(prefix))
    })
}

fn spot(board: &Board, prefixes: &Prefixes, kind: Kind, named: &str) -> Spot {
    let there = || Spot::There(named.to_string());
    match kind {
        // Before the tickets here: one may have been called that once.
        Kind::Ticket if is_key(&prefixes.theirs, named) => there(),
        Kind::Ticket => match board::find_ticket(board, named) {
            // It kept its uuid.
            Some(ticket) if ticket.moved_to.is_some() => Spot::There(ticket.id.clone()),
            Some(_) => Spot::Here,
            None => {
                if is_key(&prefixes.ours, named) {
                    Spot::Here
                } else {
                    there()
                }
            }
        },
        Kind::Project => match board::find_project(board, named) {
            Some(project) => match &project.moved_to {
                Some(id) => Spot::There(id.clone()),
                None => Spot::Here,
            },
            None => there(),
        },
        Kind::Release => match board::find_release(board, named) {
            Some(_) => Spot::Here,
            None => there(),
        },
        Kind::Milestone => {
            let is = |milestone: &&Milestone| {
                milestone.id.eq_ignore_ascii_case(named) || board::same_name(&milestone.name, named)
            };
            match board.milestones.values().find(is) {
                Some(milestone) => match &milestone.moved_to {
                    Some(id) => Spot::There(id.clone()),
                    None => Spot::Here,
                },
                None => there(),
            }
        }
    }
}

/// How the team's board finds a ticket that this machine's does not have, or
/// has no more: `None` for one that is here.
pub fn ticket_on_team(board: &Board, prefixes: &Prefixes, ticket: &str) -> Option<String> {
    match spot(board, prefixes, Kind::Ticket, ticket.trim()) {
        Spot::There(reference) => Some(reference),
        Spot::Here => None,
    }
}

/// Where a call goes that names something, decided by the first thing it
/// names: `None` for this machine, else the payload for the server.
fn by_name(
    board: &Board,
    prefixes: &Prefixes,
    function_id: &str,
    payload: &Value,
) -> Result<Option<Value>, Error> {
    let named = references(function_id, payload);
    let Some((first, rest)) = named.split_first() else {
        return Ok(None);
    };
    let apart = |here: &str, there: &str| {
        coded(
            DIFFERENT_BOARDS,
            format!(
                "{here} is on this machine's board and {there} is not. A ticket is on the same board as its parent, project and release and the tickets it comes after; kanban::team::share moves one to the team's"
            ),
        )
    };
    let place = |named: &Named| spot(board, prefixes, named.kind, &named.name);
    if let Spot::There(reference) = place(first) {
        let mut payload = payload.clone();
        let mut call_it = |named: &Named, reference: String| {
            let value = &mut payload[named.field];
            match value.get_mut(named.at) {
                Some(one) => *one = json!(reference),
                None => *value = json!(reference),
            }
        };
        call_it(first, reference);
        // The team's board doesn't know what a ticket was called here. A
        // project can have the same name on both: that one is its to find.
        for named in rest.iter().filter(|named| named.kind == Kind::Ticket) {
            match place(named) {
                Spot::There(reference) => call_it(named, reference),
                Spot::Here => return Err(apart(&named.name, &first.name)),
            }
        }
        return Ok(Some(payload));
    }
    // The rest has to be here too: say so better than "unknown project". One
    // that moved since can be taken out of what a ticket comes after.
    for named in rest.iter().filter(|named| named.field != REMOVE_AFTER) {
        if place(named) != Spot::Here {
            return Err(apart(&first.name, &named.name));
        }
    }
    Ok(None)
}

pub async fn place(ctx: &Ctx, function_id: &str, payload: &Value) -> Result<Place, Error> {
    let link = ctx.remote.link();
    let mut out = payload.clone();
    if let Some(fields) = out.as_object_mut() {
        fields.remove(BOARD_KEY);
    }
    match payload
        .get(BOARD_KEY)
        .and_then(Value::as_str)
        .map(str::trim)
    {
        Some(TEAM) => {
            return link.map(|link| Place::Team(link, out)).ok_or_else(|| {
                coded(
                    NO_TEAM_BOARD,
                    "this machine has not joined a team board (kanban::team::join)",
                )
            });
        }
        Some("local") => return Ok(Place::Here),
        None | Some("") => {}
        Some(other) => {
            return Err(invalid_request(format!(
                "board is `local` or `team`, not {other:?}"
            )));
        }
    }
    let Some(link) = link else {
        return Ok(Place::Here);
    };
    if OF_THE_TEAM.contains(&function_id) {
        return Ok(Place::Team(link, out));
    }
    if references(function_id, &out).is_empty() {
        let merged = MERGED.iter().any(|(id, _)| *id == function_id);
        return Ok(if merged {
            Place::Both(link, out)
        } else {
            Place::Here
        });
    }
    let board = ctx.store.read().await.map_err(Error::Handler)?;
    let prefixes = Prefixes::of(ctx, &board);
    Ok(match by_name(&board, &prefixes, function_id, &out)? {
        Some(payload) => Place::Team(link, payload),
        None => Place::Here,
    })
}

/// Say on an answer of the team board that it is.
pub fn mark(function_id: &str, answer: &mut Value) {
    let rows = MERGED.iter().find(|(id, _)| *id == function_id);
    if let Some(rows) = rows.and_then(|(_, field)| answer.get_mut(*field)?.as_array_mut()) {
        // A mention's shape is the chat's, and its id finds the ticket.
        for row in rows
            .iter_mut()
            .filter(|_| !function_id.starts_with("kanban::mention::"))
        {
            row[BOARD_KEY] = json!(TEAM);
        }
    } else if answer.is_object() {
        answer[BOARD_KEY] = json!(TEAM);
    }
}

/// Add what the team board answers to what this machine's did. The local
/// answer stands alone while the server is away, and says why.
pub async fn with_team(
    ctx: &Ctx,
    link: &Link,
    function_id: &str,
    payload: Value,
    mut here: Value,
) -> Result<Value, Error> {
    if function_id == LOOKUP_FN {
        return lookup(ctx, link, payload, here).await;
    }
    let mut there = match link.call_if_ready(function_id, payload.clone()).await {
        Ok(there) => there,
        Err(why) => {
            here["team_error"] = json!(why.to_string());
            return Ok(here);
        }
    };
    mark(function_id, &mut there);
    if let Some(unread) = there.get("unread").and_then(Value::as_u64) {
        here["unread"] = json!(here["unread"].as_u64().unwrap_or(0) + unread);
    }
    let field = MERGED
        .iter()
        .find_map(|(id, field)| (*id == function_id).then_some(*field))
        .unwrap_or_default();
    let (Some(ours), Some(theirs)) = (
        here.get_mut(field).and_then(Value::as_array_mut),
        there.get_mut(field).and_then(Value::as_array_mut),
    ) else {
        return Ok(here);
    };
    let limit = payload["limit"].as_u64().map(|limit| limit as usize);
    match function_id {
        // Both are the best first, with no score to compare: take turns.
        mentions::SEARCH_FN | mentions::PROJECT_SEARCH_FN | mentions::MILESTONE_SEARCH_FN => {
            let most = limit
                .unwrap_or(usize::MAX)
                .min(ours.len().max(theirs.len()) * 2);
            let mut left = std::mem::take(ours).into_iter();
            let mut right = std::mem::take(theirs).into_iter();
            while let (row, other) = (left.next(), right.next())
                && (row.is_some() || other.is_some())
            {
                ours.extend(row.into_iter().chain(other));
            }
            ours.truncate(most);
        }
        INBOX_FN => {
            ours.append(theirs);
            let mut notices: Vec<Notice> = ours
                .drain(..)
                .filter_map(|row| serde_json::from_value(row).ok())
                .collect();
            inbox::newest_first(&mut notices);
            notices.truncate(inbox::limit_of(limit));
            *ours = notices.into_iter().map(|notice| json!(notice)).collect();
        }
        _ => ours.append(theirs),
    }
    let count = ours.len();
    if here.get("count").is_some() {
        here["count"] = json!(count);
    }
    Ok(here)
}

/// The keys this machine's board does not have, looked up on the team's.
async fn lookup(
    ctx: &Ctx,
    link: &Link,
    mut payload: Value,
    mut here: Value,
) -> Result<Value, Error> {
    let missing: Vec<String> = serde_json::from_value(here["missing"].take()).unwrap_or_default();
    if missing.is_empty() {
        here["missing"] = json!(missing);
        return Ok(here);
    }
    let board = ctx.store.read().await.map_err(Error::Handler)?;
    // A ticket that moved is asked for by the key it has there.
    let asked: Vec<String> = missing
        .iter()
        .map(|key| {
            board::find_ticket(&board, key)
                .and_then(|ticket| ticket.moved_to.clone())
                .unwrap_or_else(|| key.clone())
        })
        .collect();
    let order: Vec<String> = serde_json::from_value(payload["keys"].take()).unwrap_or_default();
    payload["keys"] = json!(asked);
    let mut there = match link.call_if_ready(LOOKUP_FN, payload).await {
        Ok(there) => there,
        Err(why) => {
            here["missing"] = json!(missing);
            here["team_error"] = json!(why.to_string());
            return Ok(here);
        }
    };
    mark(LOOKUP_FN, &mut there);
    let still: Vec<String> = serde_json::from_value(there["missing"].take()).unwrap_or_default();
    let left: Vec<&String> = missing
        .iter()
        .zip(&asked)
        .filter(|(_, asked)| still.contains(asked))
        .map(|(key, _)| key)
        .collect();
    here["missing"] = json!(left);
    let mut rows: Vec<Value> = [&mut here, &mut there]
        .into_iter()
        .flat_map(|answer| {
            answer["tickets"]
                .as_array_mut()
                .map(std::mem::take)
                .unwrap_or_default()
        })
        .collect();
    // In the order the keys were asked for.
    let names = |row: &Value, key: &str| {
        let key = key.trim();
        let is = |field: &str| {
            row[field]
                .as_str()
                .is_some_and(|value| value.eq_ignore_ascii_case(key))
        };
        is("key") || is("id")
    };
    rows.sort_by_key(|row| {
        order.iter().position(|key| {
            names(row, key)
                || missing
                    .iter()
                    .zip(&asked)
                    .any(|(before, now)| before == key && names(row, now))
        })
    });
    here["tickets"] = json!(rows);
    Ok(here)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn here() -> Board {
        serde_json::from_value(json!({
            "tickets": {
                "u-1": { "id": "u-1", "key": "KAN-1", "former_keys": ["TEAM-1", "OLD-1"], "title": "t", "status": "todo", "priority": "low",
                         "created_at": "1", "updated_at": "1" },
                "u-2": { "id": "u-2", "key": "KAN-2", "title": "t", "status": "todo", "priority": "low",
                         "created_at": "1", "updated_at": "1", "deleted_at": "2", "moved_to": "TEAM-9" },
            },
            "projects": {
                "p-1": { "id": "p-1", "name": "Mine", "created_at": "1", "updated_at": "1" },
                "p-2": { "id": "p-2", "name": "Gone", "created_at": "1", "updated_at": "1",
                         "archived_at": "2", "moved_to": "p-9" },
            },
            "releases": {},
            "milestones": {
                "m-1": { "id": "m-1", "project_id": "p-1", "name": "Beta", "created_at": "1", "updated_at": "1" },
                "m-2": { "id": "m-2", "project_id": "p-2", "name": "GA", "created_at": "1", "updated_at": "1",
                         "deleted_at": "2", "moved_to": "m-9" },
            },
        }))
        .unwrap()
    }

    fn goes(function_id: &str, payload: Value) -> Result<Option<Value>, Error> {
        let prefixes = Prefixes {
            ours: vec!["KAN".into()],
            theirs: vec!["TEAM".into()],
        };
        by_name(&here(), &prefixes, function_id, &payload)
    }

    #[test]
    fn a_ticket_is_on_the_board_that_has_it() {
        for id in ["KAN-1", "kan-1", "u-1", "KAN-77", "OLD-1"] {
            assert_eq!(
                goes("kanban::ticket::get", json!({ "id": id })).unwrap(),
                None,
                "{id}"
            );
        }
        for id in ["TEAM-1", "u-77"] {
            let there = goes("kanban::ticket::get", json!({ "id": id })).unwrap();
            assert_eq!(there, Some(json!({ "id": id })));
        }
    }

    #[test]
    fn what_moved_is_followed() {
        let there = goes(
            "kanban::comment::create",
            json!({ "ticket_id": "KAN-2", "body": "b" }),
        );
        assert_eq!(
            there.unwrap(),
            Some(json!({ "ticket_id": "u-2", "body": "b" })),
            "by the uuid it kept"
        );
        let there = goes("kanban::ticket::create", json!({ "project": "gone" }));
        assert_eq!(there.unwrap(), Some(json!({ "project": "p-9" })));
    }

    #[test]
    fn a_new_ticket_follows_its_project() {
        assert_eq!(
            goes("kanban::ticket::create", json!({ "project": "mine" })).unwrap(),
            None
        );
        let payload = json!({ "title": "t", "project": "Shared" });
        assert_eq!(
            goes("kanban::ticket::create", payload.clone()).unwrap(),
            Some(payload)
        );
        assert_eq!(
            goes("kanban::ticket::create", json!({ "title": "t" })).unwrap(),
            None
        );
    }

    #[test]
    fn a_milestone_says_the_board_when_nothing_else_does() {
        let get =
            |name: &str| goes("kanban::milestone::get", json!({ "milestone": name })).unwrap();
        assert_eq!(get("beta"), None);
        assert_eq!(get("Theirs"), Some(json!({ "milestone": "Theirs" })));
        assert_eq!(get("m-2"), Some(json!({ "milestone": "m-9" })), "it moved");
        // Two projects can have one of the same name: the ticket or the project decides.
        let named = json!({ "milestone": "Theirs", "project": "Mine" });
        assert_eq!(goes("kanban::milestone::get", named).unwrap(), None);
        let filed = json!({ "id": "TEAM-1", "add_milestones": ["Beta"] });
        assert_eq!(
            goes("kanban::ticket::update", filed.clone()).unwrap(),
            Some(filed)
        );
    }

    #[test]
    fn a_ticket_here_cannot_be_filed_there() {
        let error = goes(
            "kanban::ticket::update",
            json!({ "id": "KAN-1", "project": "Shared" }),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains(DIFFERENT_BOARDS), "{error}");
        assert!(error.contains("Shared"), "{error}");
    }

    #[test]
    fn a_ticket_comes_after_others_of_its_board() {
        let create = |after: Value| {
            goes(
                "kanban::ticket::create",
                json!({ "title": "t", "after": after }),
            )
        };
        assert_eq!(create(json!(["KAN-1"])).unwrap(), None);
        assert_eq!(create(json!([])).unwrap(), None);
        let there = json!({ "title": "t", "after": ["TEAM-3", "u-2"] });
        assert_eq!(create(json!(["TEAM-3", "KAN-2"])).unwrap(), Some(there));
        for apart in [json!(["KAN-1", "TEAM-3"]), json!(["TEAM-3", "KAN-1"])] {
            let error = create(apart).unwrap_err().to_string();
            assert!(error.contains(DIFFERENT_BOARDS), "{error}");
            assert!(error.contains("KAN-1 is on this machine's"), "{error}");
        }
        let update = |payload: Value| goes("kanban::ticket::update", payload);
        let filed = json!({ "id": "TEAM-3", "add_after": ["KAN-2"], "remove_after": ["TEAM-4"] });
        let there = json!({ "id": "TEAM-3", "add_after": ["u-2"], "remove_after": ["TEAM-4"] });
        assert_eq!(update(filed).unwrap(), Some(there), "it moved");
        assert!(update(json!({ "id": "KAN-1", "add_after": ["KAN-2"] })).is_err());
        // It moved after it was put there.
        let left = json!({ "id": "KAN-1", "remove_after": ["KAN-2"] });
        assert_eq!(update(left).unwrap(), None);
    }

    #[test]
    fn a_comments_parent_is_no_ticket_and_an_empty_filter_names_nothing() {
        assert_eq!(
            goes(
                "kanban::comment::create",
                json!({ "ticket_id": "KAN-1", "parent_id": "c-1" })
            )
            .unwrap(),
            None
        );
        assert!(references("kanban::ticket::list", &json!({ "project_id": "" })).is_empty());
    }

    #[test]
    fn an_answer_says_it_is_the_teams() {
        let mut ticket = json!({ "key": "TEAM-1" });
        mark("kanban::ticket::get", &mut ticket);
        assert_eq!(ticket["board"], "team");
        let mut list = json!({ "projects": [{ "name": "a" }] });
        mark("kanban::project::list", &mut list);
        assert_eq!(
            list,
            json!({ "projects": [{ "name": "a", "board": "team" }] })
        );
    }
}
