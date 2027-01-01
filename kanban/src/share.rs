//! Moving a project, or a few tickets, from the board of this machine to its
//! team's, with comments and history.
//!
//! Tickets keep their uuid and get a key of the team board; the texts that
//! cite one of them are rewritten. Here they stay as deleted rows that name
//! the new key (`moved_to`), and a call that uses the old one goes there
//! ([`crate::route`]). This board takes no other write from the read to the
//! last mark, so nothing written meanwhile is lost; if the server fails on the
//! way, nothing changed here and the same call picks up where it stopped.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use iii_sdk::errors::Error;
use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::after;
use crate::board::{self, BoardContext};
use crate::events;
use crate::functions::{self, Ctx};
use crate::members;
use crate::milestones;
use crate::route::NO_TEAM_BOARD;
use crate::store::{Board, Change, Milestone, Plan as Steps, Project, Release, Ticket};
use crate::team::coded;

/// Through the door only: name the projects, releases and keys, then send the
/// tickets.
pub const PLAN_FN: &str = "kanban::team::import-plan";
pub const IMPORT_FN: &str = "kanban::team::import";
pub const IMPORT_FNS: [&str; 2] = [PLAN_FN, IMPORT_FN];
/// The change that says a ticket came from, or went to, another board.
const MOVED: &str = "board";
/// One call carries at most this much of a project.
const BATCH_BYTES: usize = 512 * 1024;

/* ── on the machine that shares ───────────────────────────────────────── */

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShareInput {
    /// A project of this machine's board, by id or name: all its live tickets and their subtasks.
    #[serde(default)]
    pub project: Option<String>,
    /// Or these tickets (uuid or key), with their subtasks.
    #[serde(default)]
    pub tickets: Vec<String>,
    /// Answer what would move and change nothing.
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Moved {
    /// The key on this machine's board. It still finds the ticket.
    pub from: String,
    /// The key on the team board; null with dry_run.
    pub to: Option<String>,
    pub title: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Shared {
    /// The project's id on the team board; null with dry_run or without a project.
    pub project_id: Option<String>,
    pub tickets: Vec<Moved>,
    /// Of those, the ones that are no subtask any more: their parent stays here.
    pub detached: Vec<String>,
    /// The tickets, moved or not, that no longer say that they come after another one: the two are on different boards.
    pub untied: Vec<String>,
}

/// The tickets that move, parents before their subtasks.
fn selection<'a>(board: &'a Board, input: &ShareInput) -> Result<Vec<&'a Ticket>, String> {
    let named = match (board::trimmed(input.project.as_deref()), &input.tickets) {
        (Some(project), tickets) if tickets.is_empty() => {
            let project = board::find_project(board, &project)
                .ok_or_else(|| format!("no project on this machine's board: {project}"))?;
            if project.moved_to.is_some() {
                return Err(format!("{} is on the team board already", project.name));
            }
            board
                .tickets
                .values()
                .filter(|ticket| ticket.project_id.as_deref() == Some(&project.id))
                .filter(|ticket| ticket.deleted_at.is_none())
                .collect()
        }
        (None, tickets) if !tickets.is_empty() => tickets
            .iter()
            .map(|id| {
                board::find_ticket(board, id)
                    .filter(|ticket| ticket.deleted_at.is_none())
                    .ok_or_else(|| format!("no ticket on this machine's board: {id}"))
            })
            .collect::<Result<Vec<_>, _>>()?,
        _ => return Err("pass a project, or tickets".into()),
    };
    let mut seen = HashSet::new();
    let mut chosen: Vec<&Ticket> = named
        .into_iter()
        .flat_map(|ticket| std::iter::once(ticket).chain(board::live_children(board, &ticket.id)))
        .filter(|ticket| seen.insert(ticket.id.as_str()))
        .collect();
    chosen.sort_by_key(|ticket| (ticket.parent_id.is_some(), board::key_number(ticket)));
    Ok(chosen)
}

/// The keys of the tickets that come after one on the other side once the
/// tickets `moving` are gone, by number.
fn untied(board: &Board, moving: &HashSet<&str>) -> Vec<String> {
    let mut apart: Vec<&Ticket> = board
        .tickets
        .values()
        .filter(|ticket| ticket.deleted_at.is_none())
        .filter(|ticket| {
            let goes = moving.contains(ticket.id.as_str());
            ticket.after_ids.iter().any(|id| {
                let before = board.tickets.get(id);
                before.is_some_and(|before| before.deleted_at.is_none())
                    && moving.contains(id.as_str()) != goes
            })
        })
        .collect();
    apart.sort_by_key(|ticket| board::key_number(ticket));
    apart.iter().map(|ticket| ticket.key.clone()).collect()
}

#[derive(Debug, Serialize, Deserialize)]
struct Key {
    id: String,
    key: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PlanInput {
    projects: Vec<Project>,
    /// Of those projects, in their order.
    milestones: Vec<Milestone>,
    releases: Vec<Release>,
    tickets: Vec<Key>,
}

/// What each thing is called there, by its uuid here.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Plan {
    projects: HashMap<String, String>,
    milestones: HashMap<String, String>,
    releases: HashMap<String, String>,
    keys: HashMap<String, String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ImportInput {
    tickets: Vec<Ticket>,
    /// The plans their agents wrote, by ticket.
    plans: HashMap<String, Steps>,
    /// The columns of the board they come from that close a ticket.
    done_status: String,
    canceled_status: Option<String>,
}

impl ImportInput {
    /// The column here for a ticket that was in `status` there: closed stays
    /// closed whatever the columns are called.
    fn status_on(&self, context: &BoardContext, status: &str) -> String {
        if status == self.done_status {
            context.done_status.clone()
        } else if self.canceled_status.as_deref() == Some(status) {
            let canceled = context.canceled_status.as_ref();
            canceled.unwrap_or(&context.done_status).clone()
        } else {
            context.like(status)
        }
    }
}

/// The tickets as they go out: in the team's keys, projects and releases.
fn outgoing(board: &Board, chosen: &[&Ticket], plan: &Plan) -> Vec<Ticket> {
    let keys: HashMap<String, String> = chosen
        .iter()
        .filter_map(|ticket| {
            let key = plan.keys.get(&ticket.id)?;
            Some((ticket.key.to_ascii_lowercase(), key.clone()))
        })
        .collect();
    let there = |ids: &HashMap<String, String>, id: &Option<String>| {
        id.as_ref().and_then(|id| ids.get(id).cloned())
    };
    chosen
        .iter()
        .map(|ticket| {
            let mut ticket = (*ticket).clone();
            board::rewrite_keys(&mut ticket, &keys);
            if let Some(key) = plan.keys.get(&ticket.id) {
                ticket
                    .former_keys
                    .push(std::mem::replace(&mut ticket.key, key.clone()));
            }
            ticket.project_id = there(&plan.projects, &ticket.project_id);
            ticket.release_id = there(&plan.releases, &ticket.release_id);
            ticket.milestone_ids = ticket
                .milestone_ids
                .iter()
                .filter_map(|id| plan.milestones.get(id).cloned())
                .collect();
            ticket.parent_id = ticket
                .parent_id
                .filter(|parent| plan.keys.contains_key(parent));
            // What went before it keeps its uuid there too.
            ticket.after_ids.retain(|id| {
                let before = board.tickets.get(id);
                plan.keys.contains_key(id) || before.is_some_and(|before| before.moved_to.is_some())
            });
            ticket
        })
        .collect()
}

/// Cut into calls of a size the connection takes at once.
fn batches(tickets: Vec<Ticket>, plans: &IndexMap<String, Steps>) -> Vec<Vec<Ticket>> {
    let mut batches: Vec<Vec<Ticket>> = Vec::new();
    let mut room = 0;
    for ticket in tickets {
        let sent = (&ticket, plans.get(&ticket.id));
        let size = serde_json::to_string(&sent).map_or(0, |body| body.len());
        if batches.is_empty() || size > room {
            batches.push(Vec::new());
            room = BATCH_BYTES;
        }
        room = room.saturating_sub(size);
        batches.last_mut().expect("just pushed").push(ticket);
    }
    batches
}

pub async fn share(ctx: Arc<Ctx>, input: ShareInput) -> Result<Shared, Error> {
    let link = ctx.remote.link().ok_or_else(|| {
        coded(
            NO_TEAM_BOARD,
            "this machine has not joined a team board (kanban::team::join)",
        )
    })?;
    let still = ctx.store.exclusive().await;
    let board = still.read().await.map_err(Error::Handler)?;
    let chosen = selection(&board, &input).map_err(Error::Handler)?;
    let ids: HashSet<&str> = chosen.iter().map(|ticket| ticket.id.as_str()).collect();
    let detached = chosen
        .iter()
        .filter(|ticket| {
            let parent = ticket.parent_id.as_deref();
            parent.is_some_and(|parent| !ids.contains(parent))
        })
        .map(|ticket| ticket.key.clone())
        .collect();
    let untied = untied(&board, &ids);
    let project = board::trimmed(input.project.as_deref())
        .and_then(|project| board::find_project(&board, &project));
    let moved = |plan: &Plan| {
        chosen
            .iter()
            .map(|ticket| Moved {
                from: ticket.key.clone(),
                to: plan.keys.get(&ticket.id).cloned(),
                title: ticket.title.clone(),
            })
            .collect()
    };
    if input.dry_run {
        return Ok(Shared {
            project_id: None,
            tickets: moved(&Plan::default()),
            detached,
            untied,
        });
    }

    let used = |id: fn(&Ticket) -> Option<&String>| -> HashSet<&String> {
        chosen.iter().filter_map(|ticket| id(ticket)).collect()
    };
    let mut projects = used(|ticket| ticket.project_id.as_ref());
    projects.extend(project.map(|project| &project.id));
    let releases = used(|ticket| ticket.release_id.as_ref());
    // All of a project that moves, else the ones the tickets are in.
    let steps: HashSet<&String> = chosen
        .iter()
        .flat_map(|ticket| &ticket.milestone_ids)
        .collect();
    let mut milestones: Vec<Milestone> = board
        .milestones
        .values()
        .filter(|step| step.deleted_at.is_none())
        .filter(|step| {
            steps.contains(&step.id) || project.is_some_and(|own| own.id == step.project_id)
        })
        .cloned()
        .collect();
    milestones.sort_by_key(|step| step.order);
    let ask = PlanInput {
        projects: projects
            .into_iter()
            .filter_map(|id| board.projects.get(id).cloned())
            .collect(),
        milestones,
        releases: releases
            .into_iter()
            .filter_map(|id| board.releases.get(id).cloned())
            .collect(),
        tickets: chosen
            .iter()
            .map(|ticket| Key {
                id: ticket.id.clone(),
                key: ticket.key.clone(),
            })
            .collect(),
    };
    let plan: Plan = serde_json::from_value(link.call(PLAN_FN, json!(ask)).await?)
        .map_err(|error| Error::Serde(error.to_string()))?;
    let config = ctx.store.config();
    for tickets in batches(outgoing(&board, &chosen, &plan), &board.plans) {
        let steps = |ticket: &Ticket| Some((ticket.id.clone(), board.plan(&ticket.id)?.clone()));
        let batch = ImportInput {
            plans: tickets.iter().filter_map(steps).collect(),
            tickets,
            done_status: config.done_status.clone(),
            canceled_status: config.canceled_status.clone(),
        };
        link.call(IMPORT_FN, json!(batch)).await?;
    }

    // All of it is there: now it leaves here.
    let project_id = project.and_then(|project| {
        let there = plan.projects.get(&project.id)?;
        Some((project.id.clone(), there.clone()))
    });
    let (changes, plans) = still
        .update(|board, config| {
            let before = board.clone();
            let at = board::next_at(board, chrono::Utc::now().timestamp_millis());
            let context = BoardContext::from(config);
            let mut gone = Vec::new();
            for (id, key) in &plan.keys {
                let Some(ticket) = board.tickets.get_mut(id) else {
                    continue;
                };
                ticket.moved_to = Some(key.clone());
                ticket.deleted_at = Some(at.clone());
                ticket.updated_at = at.clone();
                ticket.claim = None;
                let change = moved_change(&ticket.key, key);
                board::record(
                    ticket,
                    "ticket.deleted",
                    members::ME,
                    &at,
                    vec![change],
                    None,
                );
                gone.push(id.clone());
            }
            if let Some((here, there)) = &project_id
                && let Some(project) = board.projects.get_mut(here)
            {
                project.archived_at = Some(at.clone());
                project.updated_at = at.clone();
                project.moved_to = Some(there.clone());
                for (id, there) in &plan.milestones {
                    if let Some(step) = board.milestones.get_mut(id) {
                        step.moved_to = Some(there.clone());
                    }
                }
            }
            let changes = functions::views(board, &context, &gone)
                .into_iter()
                .flat_map(|view| {
                    functions::change_events(board, "ticket.deleted", &[view], None, &at)
                })
                .collect::<Vec<_>>();
            Ok((changes, events::plan_events(&before, board, &at)))
        })
        .await?;
    drop(still);
    let shared = Shared {
        project_id: project_id.map(|(_, there)| there),
        tickets: moved(&plan),
        detached,
        untied,
    };
    for change in &changes {
        events::announce(&ctx, change).await;
    }
    for plan in &plans {
        events::announce_plan(&ctx, plan).await;
    }
    Ok(shared)
}

fn moved_change(from: &str, to: &str) -> Change {
    Change {
        field: MOVED.into(),
        from: json!(from),
        to: json!(to),
        ..Change::default()
    }
}

/* ── on the server ────────────────────────────────────────────────────── */

/// The id of what a member brings, on this board: the same thing, one of the
/// same name (two people who bring the project `web` mean the same), or it.
fn settle<T: Clone>(
    here: &mut IndexMap<String, T>,
    brought: &T,
    id: fn(&T) -> &str,
    name: fn(&T) -> &str,
) -> String {
    if let Some(known) = here
        .get(id(brought))
        .or_else(|| board::find_entity(here, name(brought), name))
    {
        return id(known).to_string();
    }
    here.insert(id(brought).to_string(), brought.clone());
    id(brought).to_string()
}

/// The same for a milestone, whose name is its project's own.
fn settle_step(board: &mut Board, brought: &Milestone, project_id: &str) -> Option<String> {
    if let Some(known) = board.milestones.get(&brought.id) {
        return known.deleted_at.is_none().then(|| known.id.clone());
    }
    let steps = milestones::of_project(board, project_id);
    if let Some(known) = steps
        .iter()
        .find(|step| board::same_name(&step.name, &brought.name))
    {
        return Some(known.id.clone());
    }
    let step = Milestone {
        project_id: project_id.to_string(),
        order: steps.len() as u64 + 1,
        moved_to: None,
        ..brought.clone()
    };
    board.milestones.insert(step.id.clone(), step);
    Some(brought.id.clone())
}

pub async fn import_plan(ctx: Arc<Ctx>, input: PlanInput) -> Result<Plan, Error> {
    let (plan, plans) = ctx
        .store
        .update(|board, config| {
            let before = board.clone();
            let at = board::next_at(board, chrono::Utc::now().timestamp_millis());
            let mut plan = Plan::default();
            for mut project in input.projects {
                project.archived_at = None;
                project.moved_to = None;
                // How many agents it had is a matter of the rules over there.
                project.agents_changes.clear();
                let here = settle(&mut board.projects, &project, |p| &p.id, |p| &p.name);
                if let Some(known) = board.projects.get(&here)
                    && known.archived_at.is_some()
                {
                    return Err(format!(
                        "the team archived its project {}; restore it first",
                        known.name
                    )
                    .into());
                }
                plan.projects.insert(project.id, here);
            }
            for step in &input.milestones {
                let project_id = plan.projects.get(&step.project_id).cloned();
                let here = project_id.and_then(|id| settle_step(board, step, &id));
                plan.milestones
                    .extend(here.map(|here| (step.id.clone(), here)));
            }
            for release in &input.releases {
                let here = settle(&mut board.releases, release, |r| &r.id, |r| &r.name);
                plan.releases.insert(release.id.clone(), here);
            }
            for ticket in input.tickets {
                let key = match board.tickets.get(&ticket.id) {
                    Some(known) => known.key.clone(),
                    None => board::next_key(board, &config.id_prefix),
                };
                plan.keys.insert(ticket.id, key);
            }
            Ok((plan, events::plan_events(&before, board, &at)))
        })
        .await?;
    for event in &plans {
        events::announce_plan(&ctx, event).await;
    }
    Ok(plan)
}

/// A ticket that came in and nobody touched since: a repeated call may bring
/// a newer one.
fn untouched(ticket: &Ticket) -> bool {
    ticket.activity.last().is_some_and(|entry| {
        let changes = entry.changes.iter().flatten();
        changes.into_iter().any(|change| change.field == MOVED)
    })
}

/// Put a ticket a member brought on this board, under this board's rules.
fn admit(board: &mut Board, mut ticket: Ticket, context: &BoardContext, at: &str) -> bool {
    let known = board.tickets.get(&ticket.id);
    if known.is_some_and(|known| !untouched(known)) {
        return false;
    }
    // Another member's KAN-1 can come in as well: old keys stay behind.
    let from = std::mem::take(&mut ticket.former_keys)
        .pop()
        .unwrap_or_default();
    let free = |key: &str| {
        key.strip_prefix(&format!("{}-", context.prefix))
            .is_some_and(|number| number.parse::<u64>().is_ok())
            && !board
                .tickets
                .values()
                .any(|other| other.key == key && other.id != ticket.id)
    };
    if !free(&ticket.key) {
        ticket.key = match known {
            Some(known) => known.key.clone(),
            None => board::next_key(board, &context.prefix),
        };
    }
    ticket.order = board::next_order(board, &ticket.status, Some(&ticket.id));
    ticket.deleted_at = None;
    ticket.moved_to = None;
    ticket.assignee_owner = ticket.assignee.as_deref().and_then(members::owner_of);
    ticket.parent_id = ticket.parent_id.filter(|id| board.tickets.contains_key(id));
    ticket.project_id = ticket
        .project_id
        .filter(|id| board.projects.contains_key(id));
    ticket.release_id = ticket
        .release_id
        .filter(|id| board.releases.contains_key(id));
    ticket.milestone_ids.retain(|id| {
        let step = milestones::live(board, id);
        step.is_some_and(|step| Some(&step.project_id) == ticket.project_id.as_ref())
    });
    // The rest of a big project is still on its way: one that isn't here stays.
    let mut named = HashSet::new();
    ticket
        .after_ids
        .retain(|id| *id != ticket.id && named.insert(id.clone()));
    ticket.after_ids = after::restored(board, &ticket);
    ticket.after_ids.truncate(after::MAX_AFTER);
    let machine = members::acting().map(|member| member.machine);
    for comment in &mut ticket.comments {
        comment.ticket_id = ticket.id.clone();
        if let Some(question) = &mut comment.question
            && comment.recorded_by.is_none()
        {
            question.asked_on = machine.clone();
        }
    }
    for entry in &mut ticket.activity {
        entry.ticket_id = ticket.id.clone();
    }
    ticket.updated_at = at.to_string();
    let change = moved_change(&from, &ticket.key);
    let who = members::me();
    board::record(&mut ticket, "ticket.updated", &who, at, vec![change], None);
    board.tickets.insert(ticket.id.clone(), ticket);
    true
}

pub async fn import(ctx: Arc<Ctx>, mut input: ImportInput) -> Result<Value, Error> {
    let imported = ctx
        .store
        .update(|board, config| {
            let context = BoardContext::from(config);
            let mut imported = 0;
            for mut ticket in std::mem::take(&mut input.tickets) {
                ticket.status = input.status_on(&context, &ticket.status);
                if let Some(claim) = &mut ticket.claim {
                    claim.status = input.status_on(&context, &claim.status);
                }
                // Each write is stamped after the one before it.
                let at = board::next_at(board, chrono::Utc::now().timestamp_millis());
                let id = ticket.id.clone();
                if admit(board, ticket, &context, &at) {
                    imported += 1;
                    board
                        .plans
                        .extend(input.plans.remove(&id).map(|plan| (id, plan)));
                }
            }
            Ok(imported)
        })
        .await?;
    // A project is too many events: the pages read the board again.
    events::announce_reload(&ctx).await;
    Ok(json!({ "imported": imported }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::KanbanConfig;

    fn board(tickets: Value) -> Board {
        let tickets: serde_json::Map<String, Value> = tickets
            .as_array()
            .unwrap()
            .iter()
            .map(|fields| {
                let mut ticket = json!({
                    "title": "t", "status": "todo", "priority": "low", "created_at": "1", "updated_at": "1",
                });
                for (key, value) in fields.as_object().unwrap() {
                    ticket[key] = value.clone();
                }
                (ticket["id"].as_str().unwrap().to_string(), ticket)
            })
            .collect();
        serde_json::from_value(json!({
            "next_number": 9,
            "tickets": tickets,
            "projects": { "p": { "id": "p", "name": "Web", "created_at": "1", "updated_at": "1" } },
        }))
        .unwrap()
    }

    fn of_project() -> ShareInput {
        ShareInput {
            project: Some("web".into()),
            tickets: Vec::new(),
            dry_run: false,
        }
    }

    const AT: &str = "2026-12-27T10:00:00.000Z";

    fn team() -> BoardContext {
        BoardContext::from(&KanbanConfig {
            id_prefix: "TEAM".into(),
            ..KanbanConfig::default()
        })
    }

    #[test]
    fn a_project_moves_with_its_subtasks_and_parents_go_first() {
        let board = board(json!([
            { "id": "c", "key": "KAN-1", "parent_id": "a" },
            { "id": "a", "key": "KAN-2", "project_id": "p" },
            { "id": "gone", "key": "KAN-3", "project_id": "p", "deleted_at": "1" },
            { "id": "other", "key": "KAN-4" },
        ]));
        let ids: Vec<&str> = selection(&board, &of_project())
            .unwrap()
            .iter()
            .map(|ticket| ticket.id.as_str())
            .collect();
        assert_eq!(ids, ["a", "c"]);
        let both = ShareInput {
            tickets: vec!["KAN-1".into()],
            ..of_project()
        };
        assert!(selection(&board, &both).is_err(), "one or the other");
    }

    #[test]
    fn keys_follow_in_the_texts_and_what_stays_keeps_its_own() {
        let board = board(json!([
            { "id": "a", "key": "KAN-1", "project_id": "p", "title": "after KAN-2", "description": "see kan-2, KAN-4 and KAN-20" },
            { "id": "b", "key": "KAN-2", "project_id": "p", "parent_id": "stays" },
        ]));
        let chosen = selection(&board, &of_project()).unwrap();
        let plan = Plan {
            projects: HashMap::from([("p".into(), "p-9".into())]),
            keys: HashMap::from([("a".into(), "TEAM-7".into()), ("b".into(), "TEAM-8".into())]),
            ..Plan::default()
        };
        let out = outgoing(&board, &chosen, &plan);
        let first = out.iter().find(|ticket| ticket.id == "a").unwrap();
        assert_eq!(first.key, "TEAM-7");
        assert_eq!(first.title, "after TEAM-8");
        assert_eq!(first.description, "see TEAM-8, KAN-4 and KAN-20");
        assert_eq!(first.project_id.as_deref(), Some("p-9"));
        let second = out.iter().find(|ticket| ticket.id == "b").unwrap();
        assert_eq!(second.parent_id, None);
    }

    #[test]
    fn a_ticket_comes_after_the_ones_that_are_there_too() {
        let board = board(json!([
            { "id": "a", "key": "KAN-1", "project_id": "p", "after_ids": ["b", "stays", "went", "gone"] },
            { "id": "b", "key": "KAN-2", "project_id": "p" },
            { "id": "stays", "key": "KAN-3" },
            { "id": "follows", "key": "KAN-4", "after_ids": ["b"] },
            { "id": "went", "key": "KAN-5", "deleted_at": "1", "moved_to": "TEAM-1" },
            { "id": "gone", "key": "KAN-6", "deleted_at": "1" },
            { "id": "alone", "key": "KAN-10", "after_ids": ["stays", "went"] },
        ]));
        let chosen = selection(&board, &of_project()).unwrap();
        let plan = Plan {
            keys: HashMap::from([("a".into(), "TEAM-7".into()), ("b".into(), "TEAM-8".into())]),
            ..Plan::default()
        };
        let out = outgoing(&board, &chosen, &plan);
        let first = out.iter().find(|ticket| ticket.id == "a").unwrap();
        assert_eq!(first.after_ids, ["b", "went"]);
        let moving = chosen.iter().map(|ticket| ticket.id.as_str()).collect();
        assert_eq!(untied(&board, &moving), ["KAN-1", "KAN-4"]);
    }

    #[test]
    fn a_repeated_import_replaces_until_somebody_touched_the_ticket() {
        let mut there = Board::empty();
        let incoming = |title: &str| {
            let source = board(
                json!([{ "id": "a", "key": "TEAM-7", "former_keys": ["KAN-1"], "title": title }]),
            );
            source.tickets["a"].clone()
        };
        assert!(admit(&mut there, incoming("one"), &team(), AT));
        assert!(admit(&mut there, incoming("two"), &team(), AT));
        assert_eq!(there.tickets["a"].title, "two");
        assert_eq!(there.tickets["a"].key, "TEAM-7");
        let last = there.tickets["a"].activity.last().unwrap();
        assert_eq!(
            last.changes.as_deref(),
            Some(&[moved_change("KAN-1", "TEAM-7")][..])
        );
        board::update_ticket(
            &mut there,
            "TEAM-7",
            &board::UpdatePatch {
                title: Some("theirs".into()),
                ..board::UpdatePatch::default()
            },
            "bruno",
            &team(),
            AT,
        )
        .unwrap();
        assert!(!admit(&mut there, incoming("three"), &team(), AT));
        assert_eq!(there.tickets["a"].title, "theirs");
    }

    #[test]
    fn an_import_follows_the_rules_of_the_board_it_comes_to() {
        let mut there = board(json!([{ "id": "x", "key": "TEAM-7" }]));
        let source = board(json!([
            { "id": "a", "key": "TEAM-7", "project_id": "nowhere", "parent_id": "nobody" },
            { "id": "b", "key": "EVIL-1", "status": "done" },
        ]));
        for ticket in source.tickets.values() {
            admit(&mut there, ticket.clone(), &team(), AT);
        }
        let first = &there.tickets["a"];
        assert_eq!(first.key, "TEAM-9", "TEAM-7 is another ticket's");
        assert_eq!((&first.project_id, &first.parent_id), (&None, &None));
        assert_eq!(there.tickets["b"].key, "TEAM-10");
    }

    #[test]
    fn an_import_closes_no_circle() {
        let mut there = Board::empty();
        let many: Vec<String> = (0..20).map(|n| format!("n{n}")).collect();
        let source = board(json!([
            { "id": "a", "key": "TEAM-1", "after_ids": ["a", "b", "b"] },
            { "id": "b", "key": "TEAM-2", "after_ids": ["c"] },
            { "id": "c", "key": "TEAM-3", "after_ids": ["a", "d"] },
            { "id": "e", "key": "TEAM-4", "after_ids": many },
        ]));
        // "a" comes in before the one it names, as in a project of several calls.
        for id in ["a", "b", "c", "e"] {
            admit(&mut there, source.tickets[id].clone(), &team(), AT);
        }
        assert_eq!(there.tickets["a"].after_ids, ["b"]);
        assert_eq!(there.tickets["b"].after_ids, ["c"]);
        assert_eq!(there.tickets["c"].after_ids, ["d"]);
        assert_eq!(there.tickets["e"].after_ids, many[..after::MAX_AFTER]);
    }

    #[test]
    fn a_closed_ticket_stays_closed_whatever_the_column_is_called() {
        let from = ImportInput {
            plans: HashMap::new(),
            tickets: Vec::new(),
            done_status: "shipped".into(),
            canceled_status: Some("dropped".into()),
        };
        for (there, here) in [
            ("shipped", "done"),
            ("dropped", "canceled"),
            ("todo", "todo"),
            ("design", "backlog"),
        ] {
            assert_eq!(from.status_on(&team(), there), here, "{there}");
        }
    }

    #[test]
    fn a_big_project_goes_in_several_calls() {
        let text = "x".repeat(200 * 1024);
        let tickets: Vec<Ticket> = (1..=5)
            .map(|n| {
                let one = board(json!([{ "id": format!("t{n}"), "key": format!("KAN-{n}"), "description": text }]));
                one.tickets.values().next().unwrap().clone()
            })
            .collect();
        let sizes: Vec<usize> = batches(tickets, &IndexMap::new())
            .iter()
            .map(Vec::len)
            .collect();
        assert_eq!(sizes, [2, 2, 1]);
    }
}
