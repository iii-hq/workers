//! Milestones: the steps of one project, in order, each with a due date. Pure
//! functions over the [`Board`], like [`crate::plan`]; the handlers below run
//! them under the store lock.
//!
//! A ticket is in none, one or several milestones of its own project, whatever
//! its parent is in. A milestone stores its own fields and that a person
//! completed it; its counts and its state are worked out from its live tickets.

use std::collections::HashMap;
use std::sync::Arc;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::board::{
    self, BoardContext, TicketBrief, change, clean_day, find_project, key_number, live_children,
    name_line, project_name, record, same_name, trimmed,
};
use crate::config::KanbanConfig;
use crate::days::{self, Calendar, Offset};
use crate::functions::{Ctx, Outcome, apply as write, double_option, refused, views};
use crate::plan::natural_cmp;
use crate::schedule::{Dates, schedule};
use crate::stages::{Stage, Stages};
use crate::store::{Board, Change, Milestone, Project, Ticket, config_snapshot};

/// A milestone and a ticket of two projects were asked to go together.
pub const OTHER_PROJECT: &str = "MILESTONE_OTHER_PROJECT";
/// An agent asked for what only a person decides.
pub const PERSON_ONLY: &str = "MILESTONE_PERSON_ONLY";

/// Most characters of a milestone's name.
pub const MAX_NAME_CHARS: usize = 120;
/// Most characters of a milestone's description.
pub const MAX_DESCRIPTION_CHARS: usize = 20_000;

/// A milestone in short: what a ticket says it is in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MilestoneRef {
    pub id: String,
    pub name: String,
}

impl From<&Milestone> for MilestoneRef {
    fn from(milestone: &Milestone) -> Self {
        Self {
            id: milestone.id.clone(),
            name: milestone.name.clone(),
        }
    }
}

/// The milestones of these ids the board has, in the order given.
pub fn refs(board: &Board, ids: &[String]) -> Vec<MilestoneRef> {
    ids.iter()
        .filter_map(|id| live(board, id))
        .map(MilestoneRef::from)
        .collect()
}

/// A milestone by its exact id, unless it was deleted.
pub(crate) fn live<'a>(board: &'a Board, id: &str) -> Option<&'a Milestone> {
    board
        .milestones
        .get(id)
        .filter(|milestone| milestone.deleted_at.is_none())
}

/// The milestones of a project, in order.
pub fn of_project<'a>(board: &'a Board, project_id: &str) -> Vec<&'a Milestone> {
    let mut steps: Vec<&Milestone> = board
        .milestones
        .values()
        .filter(|milestone| milestone.deleted_at.is_none() && milestone.project_id == project_id)
        .collect();
    steps.sort_by(|a, b| {
        a.order
            .cmp(&b.order)
            .then_with(|| a.created_at.cmp(&b.created_at))
    });
    steps
}

fn project_label(board: &Board, id: &str) -> String {
    match project_name(board, Some(id)) {
        Value::String(name) => name,
        _ => id.to_string(),
    }
}

/// The milestone `reference` names: its id, or its name in `project`. Without a
/// project, a name only one milestone of the board has will do. A name of
/// another project's milestone is that milestone, for the caller to refuse.
pub fn resolve<'a>(
    board: &'a Board,
    reference: &str,
    project: Option<&str>,
) -> Result<&'a Milestone, String> {
    let wanted = reference.trim();
    if let Some(found) = board
        .milestones
        .values()
        .find(|milestone| !wanted.is_empty() && milestone.id.eq_ignore_ascii_case(wanted))
    {
        if found.deleted_at.is_some() {
            return Err(format!(
                "milestone {} was deleted; kanban::milestone::list shows the ones there are",
                found.name
            ));
        }
        return Ok(found);
    }
    let named: Vec<&Milestone> = board
        .milestones
        .values()
        .filter(|milestone| {
            milestone.deleted_at.is_none()
                && !wanted.is_empty()
                && same_name(&milestone.name, wanted)
        })
        .collect();
    if let Some(own) = named
        .iter()
        .find(|milestone| Some(milestone.project_id.as_str()) == project)
    {
        return Ok(own);
    }
    match named.as_slice() {
        [] => Err(match project {
            Some(project) => format!(
                "milestone not found: {reference}; {} has {}",
                project_label(board, project),
                match of_project(board, project).as_slice() {
                    [] => "none yet: kanban::milestone::create makes one".to_string(),
                    steps => steps
                        .iter()
                        .map(|step| step.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                }
            ),
            None => format!(
                "milestone not found: {reference}; kanban::milestone::list shows them, with their ids"
            ),
        }),
        [only] => Ok(only),
        several => Err(format!(
            "{} projects have a milestone named {} ({}); pass its id, or the project with its name",
            several.len(),
            several[0].name,
            several
                .iter()
                .map(|milestone| project_label(board, &milestone.project_id))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/* ── a ticket's milestones ────────────────────────────────────────────── */

/// What a write asks of a ticket's milestones, each by id or name: the whole
/// set, then the ones out, then the ones in.
#[derive(Debug, Clone, Copy, Default)]
pub struct Filing<'a> {
    pub set: Option<&'a [String]>,
    pub add: &'a [String],
    pub remove: &'a [String],
}

/// Where a ticket ends up: its project and its milestones.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filed {
    pub project_id: Option<String>,
    pub milestone_ids: Vec<String>,
    /// The ones it left because it changed project.
    pub left: Vec<MilestoneRef>,
    out: Vec<String>,
    into: Vec<String>,
}

impl Filed {
    /// A line each: out of one, into another.
    pub fn milestone_changes(&self) -> Vec<Change> {
        let out = self
            .out
            .iter()
            .map(|name| change("milestone", json!(name), Value::Null));
        let into = self
            .into
            .iter()
            .map(|name| change("milestone", Value::Null, json!(name)));
        out.chain(into).collect()
    }
}

/// Put a ticket of `project_id` in the milestones `wanted` names: `ids` gains
/// them, and the project is theirs when it had none.
fn enter(
    board: &Board,
    who: &str,
    project_id: &mut Option<String>,
    ids: &mut Vec<String>,
    wanted: &[String],
) -> Result<(), String> {
    for reference in wanted {
        let milestone = resolve(board, reference, project_id.as_deref())?;
        let own = project_label(board, &milestone.project_id);
        match &project_id {
            Some(project) if *project != milestone.project_id => {
                return Err(format!(
                    "{OTHER_PROJECT}: {} is a milestone of {own}, and {who} is in {}; a ticket is only in milestones of its own project. Move it to {own} first, or pick a milestone of its project",
                    milestone.name,
                    project_label(board, project),
                ));
            }
            Some(_) => {}
            None => {
                if board
                    .projects
                    .get(&milestone.project_id)
                    .is_some_and(|project| project.archived_at.is_some())
                {
                    return Err(format!(
                        "project {own} is archived; restore it before filing tickets under it"
                    ));
                }
                *project_id = Some(milestone.project_id.clone());
            }
        }
        if !ids.contains(&milestone.id) {
            ids.push(milestone.id.clone());
        }
    }
    Ok(())
}

/// Work out a ticket's milestones without touching the board. `who` is the
/// ticket as an error names it, `project` the one it is in after the write,
/// `current` the milestones it is in before it.
///
/// A ticket is in milestones of its own project only: changing project leaves
/// the others, a ticket without a project gets the milestone's, and one of
/// another project is refused.
pub fn file(
    board: &Board,
    who: &str,
    project: Option<String>,
    current: &[String],
    filing: &Filing<'_>,
) -> Result<Filed, String> {
    let mut project_id = project;
    let mut left = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    for id in current {
        match live(board, id) {
            Some(milestone) if project_id.as_ref() != Some(&milestone.project_id) => {
                left.push(MilestoneRef::from(milestone));
            }
            _ => ids.push(id.clone()),
        }
    }
    if let Some(set) = filing.set {
        ids.clear();
        enter(board, who, &mut project_id, &mut ids, set)?;
    }
    for reference in filing.remove {
        let gone = resolve(board, reference, project_id.as_deref())?;
        ids.retain(|id| *id != gone.id);
    }
    enter(board, who, &mut project_id, &mut ids, filing.add)?;
    let name = |id: &String| {
        board
            .milestones
            .get(id)
            .map_or_else(|| id.clone(), |milestone| milestone.name.clone())
    };
    let out: Vec<String> = current
        .iter()
        .filter(|id| !ids.contains(id))
        .map(name)
        .collect();
    let into: Vec<String> = ids
        .iter()
        .filter(|id| !current.contains(id))
        .map(name)
        .collect();
    ids.sort_by_key(|id| board.milestones.get(id).map_or(u64::MAX, |m| m.order));
    left.retain(|milestone| !ids.contains(&milestone.id));
    Ok(Filed {
        project_id,
        milestone_ids: ids,
        left,
        out,
        into,
    })
}

/// The same for the live subtasks of `parent`, which go into the milestones the
/// write names (`add_subtasks`), or into all of the parent's when it names none.
pub fn file_subtasks(
    board: &Board,
    parent: &str,
    filed: &Filed,
    filing: &Filing<'_>,
) -> Result<Vec<(String, Filed)>, String> {
    let named = filing
        .set
        .unwrap_or_default()
        .iter()
        .chain(filing.add)
        .map(|reference| {
            resolve(board, reference, filed.project_id.as_deref())
                .map(|milestone| milestone.id.clone())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let add = if named.is_empty() {
        filed.milestone_ids.clone()
    } else {
        named
    };
    live_children(board, parent)
        .into_iter()
        .map(|child| {
            let filed = file(
                board,
                &child.key,
                child.project_id.clone(),
                &child.milestone_ids,
                &Filing {
                    add: &add,
                    ..Filing::default()
                },
            )?;
            Ok((child.id.clone(), filed))
        })
        .collect()
}

/// Put a ticket where [`file`] said and return the lines of its activity: its
/// project when that changed, then each milestone. The caller records them.
pub fn apply(board: &mut Board, ticket_id: &str, filed: &Filed) -> Vec<Change> {
    let before = board.tickets[ticket_id].project_id.clone();
    let mut changes = Vec::new();
    if before != filed.project_id {
        changes.push(change(
            "project",
            project_name(board, before.as_deref()),
            project_name(board, filed.project_id.as_deref()),
        ));
    }
    changes.extend(filed.milestone_changes());
    if !changes.is_empty() {
        let ticket = board
            .tickets
            .get_mut(ticket_id)
            .expect("resolved id exists");
        ticket.project_id = filed.project_id.clone();
        ticket.milestone_ids = filed.milestone_ids.clone();
    }
    changes
}

/* ── views ────────────────────────────────────────────────────────────── */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MilestoneState {
    /// Nothing in it has started.
    Planned,
    Active,
    /// Every ticket is done; a person has yet to complete it.
    Ready,
    Completed,
}

/// Live tickets by stage. A canceled ticket is in none of them, nor in `total`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StageCounts {
    pub done: u64,
    pub review: u64,
    pub doing: u64,
    pub todo: u64,
    pub total: u64,
}

impl StageCounts {
    pub fn of<'a>(tickets: impl IntoIterator<Item = &'a Ticket>, stages: &Stages) -> Self {
        let mut counts = Self::default();
        for ticket in tickets {
            match stages.of(&ticket.status) {
                Stage::Done => counts.done += 1,
                Stage::Review => counts.review += 1,
                Stage::Doing => counts.doing += 1,
                Stage::Todo => counts.todo += 1,
                Stage::Canceled => continue,
            }
            counts.total += 1;
        }
        counts
    }

    pub fn open(&self) -> u64 {
        self.total - self.done
    }
}

pub fn state(milestone: &Milestone, counts: &StageCounts) -> MilestoneState {
    if milestone.completed_at.is_some() {
        MilestoneState::Completed
    } else if counts.todo == counts.total {
        MilestoneState::Planned
    } else if counts.done == counts.total {
        MilestoneState::Ready
    } else {
        MilestoneState::Active
    }
}

/// The live tickets of every milestone, in one pass over the board.
pub fn members(board: &Board) -> HashMap<&str, Vec<&Ticket>> {
    let mut members: HashMap<&str, Vec<&Ticket>> = HashMap::new();
    for ticket in board.tickets.values() {
        if ticket.deleted_at.is_none() {
            for id in &ticket.milestone_ids {
                members.entry(id.as_str()).or_default().push(ticket);
            }
        }
    }
    members
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct MilestoneView {
    #[serde(flatten)]
    pub milestone: Milestone,
    /// planned: nothing in it has started. active. ready: every ticket is done and a person has yet to complete it. completed.
    pub state: MilestoneState,
    /// Live tickets by stage; canceled ones are in no count.
    pub counts: StageCounts,
    pub open_questions: u64,
    /// Tickets of a completed milestone that are not done (0 while it is not completed).
    pub reopened: u64,
}

pub fn view(milestone: &Milestone, tickets: &[&Ticket], stages: &Stages) -> MilestoneView {
    let counts = StageCounts::of(tickets.iter().copied(), stages);
    MilestoneView {
        state: state(milestone, &counts),
        reopened: if milestone.completed_at.is_some() {
            counts.open()
        } else {
            0
        },
        open_questions: tickets
            .iter()
            .map(|ticket| crate::questions::open_questions(ticket))
            .sum(),
        counts,
        milestone: milestone.clone(),
    }
}

pub(crate) fn view_of(board: &Board, id: &str, context: &BoardContext) -> MilestoneView {
    view(
        &board.milestones[id],
        members(board).get(id).map_or(&[], Vec::as_slice),
        &context.stages(),
    )
}

/// Milestones by project name, then in their order. Of one project, archived or
/// not; without one, of every project that is not archived.
pub fn list<'a>(
    board: &'a Board,
    project: Option<&str>,
    include_completed: bool,
) -> Vec<&'a Milestone> {
    let mut projects: Vec<&Project> = board
        .projects
        .values()
        .filter(|entry| match project {
            Some(id) => entry.id == id,
            None => entry.archived_at.is_none(),
        })
        .collect();
    projects.sort_by(|a, b| natural_cmp(&a.name, &b.name));
    projects
        .into_iter()
        .flat_map(|project| of_project(board, &project.id))
        .filter(|milestone| include_completed || milestone.completed_at.is_none())
        .collect()
}

/* ── mutations ────────────────────────────────────────────────────────── */

/// Fields of `kanban::milestone::create` / `update`. `None` = leave alone;
/// `Some(None)` = clear the date.
#[derive(Debug, Clone, Default)]
pub struct MilestoneFields {
    pub name: Option<String>,
    pub description: Option<String>,
    pub target_at: Option<Option<String>>,
    pub start_at: Option<Option<String>>,
}

pub(crate) fn clean_name(
    board: &Board,
    project_id: &str,
    raw: &str,
    except: Option<&str>,
) -> Result<String, String> {
    let name = trimmed(Some(&name_line(raw))).ok_or("milestone name is required")?;
    let length = name.chars().count();
    if length > MAX_NAME_CHARS {
        return Err(format!(
            "a milestone's name has at most {MAX_NAME_CHARS} characters, got {length}: say in a few words what will be true when it is over, and put the rest in its description"
        ));
    }
    for other in board
        .milestones
        .values()
        .filter(|other| Some(other.id.as_str()) != except)
    {
        if other.id.eq_ignore_ascii_case(&name) {
            return Err(format!(
                "{name} is the id of another milestone; choose a different name"
            ));
        }
        if other.deleted_at.is_none()
            && other.project_id == project_id
            && same_name(&other.name, &name)
        {
            return Err(format!(
                "{} already has a milestone named {}; put tickets in that one, or choose another name",
                project_label(board, project_id),
                other.name
            ));
        }
    }
    Ok(name)
}

pub(crate) fn clean_description(raw: Option<&str>) -> Result<String, String> {
    let description = raw.unwrap_or_default().trim();
    let length = description.chars().count();
    if length > MAX_DESCRIPTION_CHARS {
        return Err(format!(
            "a milestone's description has at most {MAX_DESCRIPTION_CHARS} characters, got {length}: keep what the milestone is about, and put the work in its tickets"
        ));
    }
    Ok(description.to_string())
}

fn check_days(start: Option<&str>, target: Option<&str>) -> Result<(), String> {
    match (start, target) {
        (Some(start), Some(target)) if start > target => Err(format!(
            "start_at {start} is after target_at {target}; a milestone starts on or before the day it is due"
        )),
        _ => Ok(()),
    }
}

fn clean_date(
    field: &str,
    wanted: &Option<Option<String>>,
) -> Result<Option<Option<String>>, String> {
    match wanted {
        Some(Some(day)) => clean_day(field, day).map(Some),
        Some(None) => Ok(Some(None)),
        None => Ok(None),
    }
}

/// Write `ids` as the order of their project's milestones, from 1.
fn number(board: &mut Board, ids: &[String]) {
    for (index, id) in ids.iter().enumerate() {
        let order = index as u64 + 1;
        if board.milestones[id].order != order {
            board
                .milestones
                .get_mut(id)
                .expect("listed milestone exists")
                .order = order;
        }
    }
}

fn ids_of(board: &Board, project_id: &str) -> Vec<String> {
    of_project(board, project_id)
        .into_iter()
        .map(|milestone| milestone.id.clone())
        .collect()
}

/// Create a milestone and return its id. `after` is the one it comes after:
/// `None` = the last, `Some(None)` = none, it comes first.
pub fn create(
    board: &mut Board,
    project: &str,
    fields: &MilestoneFields,
    after: Option<Option<&str>>,
    at: &str,
) -> Result<String, String> {
    let project = find_project(board, project).ok_or_else(|| {
        format!("project not found: {project}; kanban::project::list shows the ones there are")
    })?;
    if project.archived_at.is_some() {
        return Err(format!(
            "project {} is archived; restore it before planning it",
            project.name
        ));
    }
    let project_id = project.id.clone();
    let name = clean_name(
        board,
        &project_id,
        fields.name.as_deref().unwrap_or_default(),
        None,
    )?;
    let description = clean_description(fields.description.as_deref())?;
    let target_at = clean_date("target_at", &fields.target_at)?.flatten();
    let start_at = clean_date("start_at", &fields.start_at)?.flatten();
    check_days(start_at.as_deref(), target_at.as_deref())?;
    let mut order = ids_of(board, &project_id);
    let place = match after {
        None => order.len(),
        Some(None) => 0,
        Some(Some(reference)) => {
            let before = in_project(board, reference, &project_id)?;
            order
                .iter()
                .position(|id| *id == before.id)
                .map_or(0, |index| index + 1)
        }
    };
    let id = board::new_id();
    order.insert(place, id.clone());
    board.milestones.insert(
        id.clone(),
        Milestone {
            id: id.clone(),
            project_id,
            name,
            description,
            target_at,
            start_at,
            created_at: at.to_string(),
            updated_at: at.to_string(),
            ..Milestone::default()
        },
    );
    number(board, &order);
    Ok(id)
}

/// A milestone of this project; one of another is refused.
fn in_project<'a>(
    board: &'a Board,
    reference: &str,
    project_id: &str,
) -> Result<&'a Milestone, String> {
    let found = resolve(board, reference, Some(project_id))?;
    if found.project_id != project_id {
        return Err(format!(
            "{OTHER_PROJECT}: {} is a milestone of {}, not of {}",
            found.name,
            project_label(board, &found.project_id),
            project_label(board, project_id),
        ));
    }
    Ok(found)
}

/// The milestone a function's `milestone` and `project` name.
pub fn named<'a>(
    board: &'a Board,
    reference: &str,
    project: Option<&str>,
) -> Result<&'a Milestone, String> {
    match trimmed(project) {
        None => resolve(board, reference, None),
        Some(project) => {
            let id = find_project(board, &project)
                .ok_or_else(|| format!("project not found: {project}"))?
                .id
                .clone();
            in_project(board, reference, &id)
        }
    }
}

/// Change a milestone. `order` is its new place in the project, from 1.
/// Returns its id.
pub fn update(
    board: &mut Board,
    reference: &str,
    project: Option<&str>,
    fields: &MilestoneFields,
    order: Option<u64>,
    at: &str,
) -> Result<String, String> {
    let current = named(board, reference, project)?.clone();
    let id = current.id.clone();
    let mut next = current.clone();
    if let Some(name) = &fields.name {
        next.name = clean_name(board, &current.project_id, name, Some(&id))?;
    }
    if let Some(description) = &fields.description {
        next.description = clean_description(Some(description))?;
    }
    if let Some(day) = clean_date("target_at", &fields.target_at)? {
        next.target_at = day;
    }
    if let Some(day) = clean_date("start_at", &fields.start_at)? {
        next.start_at = day;
    }
    check_days(next.start_at.as_deref(), next.target_at.as_deref())?;
    let mut ids = ids_of(board, &current.project_id);
    if let Some(order) = order {
        ids.retain(|other| *other != id);
        let place = usize::try_from(order.max(1) - 1).unwrap_or(usize::MAX);
        ids.insert(place.min(ids.len()), id.clone());
    }
    let moved = ids != ids_of(board, &current.project_id);
    if next != current || moved {
        next.updated_at = at.to_string();
        board.milestones.insert(id.clone(), next);
        number(board, &ids);
    }
    Ok(id)
}

/// Mark a milestone as completed. Its tickets that are not done must go
/// somewhere: `move_open_to` is another milestone of the project, `Some(None)`
/// takes them out of this one, `None` is an error when there are any. Returns
/// the milestone's id and the ids of the tickets moved.
pub fn complete(
    board: &mut Board,
    reference: &str,
    project: Option<&str>,
    move_open_to: Option<Option<String>>,
    by: &str,
    context: &BoardContext,
    at: &str,
) -> Result<(String, Vec<String>), String> {
    let milestone = named(board, reference, project)?;
    if milestone.completed_at.is_some() {
        return Err(format!("milestone {} is already completed", milestone.name));
    }
    let (id, name, project_id) = (
        milestone.id.clone(),
        milestone.name.clone(),
        milestone.project_id.clone(),
    );
    let stages = context.stages();
    let mut open: Vec<&Ticket> = board
        .tickets
        .values()
        .filter(|ticket| {
            ticket.deleted_at.is_none()
                && ticket.milestone_ids.contains(&id)
                && stages.of(&ticket.status).is_open()
        })
        .collect();
    open.sort_by_key(|ticket| key_number(ticket));
    let open: Vec<String> = open.into_iter().map(|ticket| ticket.id.clone()).collect();
    // Where the open tickets go matters only when there are some.
    let target = match &move_open_to {
        _ if open.is_empty() => None,
        None => {
            return Err(format!(
                "{} not done; choose where they go (move_open_to: another milestone, or null to leave them in none)",
                match open.len() {
                    1 => "1 ticket is".to_string(),
                    many => format!("{many} tickets are"),
                }
            ));
        }
        Some(None) => None,
        Some(Some(wanted)) => {
            let target = in_project(board, wanted, &project_id)?;
            if target.id == id {
                return Err(format!("cannot move the open tickets into {name} itself"));
            }
            if target.completed_at.is_some() {
                return Err(format!(
                    "milestone {} is already completed; pick one that is open",
                    target.name
                ));
            }
            Some(target.id.clone())
        }
    };
    for ticket_id in &open {
        take_out(board, ticket_id, &id, target.as_slice(), by, at)?;
    }
    let milestone = board.milestones.get_mut(&id).expect("resolved id exists");
    milestone.completed_at = Some(at.to_string());
    milestone.completed_by = Some(by.to_string());
    milestone.updated_at = at.to_string();
    Ok((id, open))
}

/// Take a ticket out of a milestone, into others when `into` names any, with a
/// line each in its activity.
fn take_out(
    board: &mut Board,
    ticket_id: &str,
    milestone_id: &str,
    into: &[String],
    actor: &str,
    at: &str,
) -> Result<(), String> {
    let ticket = &board.tickets[ticket_id];
    let filed = file(
        board,
        &ticket.key,
        ticket.project_id.clone(),
        &ticket.milestone_ids,
        &Filing {
            remove: &[milestone_id.to_string()],
            add: into,
            set: None,
        },
    )?;
    let changes = apply(board, ticket_id, &filed);
    let ticket = board
        .tickets
        .get_mut(ticket_id)
        .expect("listed ticket exists");
    ticket.updated_at = at.to_string();
    record(ticket, "ticket.updated", actor, at, changes, None);
    Ok(())
}

/// Open a completed milestone again. Tickets moved out when it was completed
/// stay where they went. Reopening an open one changes nothing.
pub fn reopen(
    board: &mut Board,
    reference: &str,
    project: Option<&str>,
    at: &str,
) -> Result<String, String> {
    let milestone = named(board, reference, project)?;
    let id = milestone.id.clone();
    if milestone.completed_at.is_some() {
        let milestone = board.milestones.get_mut(&id).expect("resolved id exists");
        milestone.completed_at = None;
        milestone.completed_by = None;
        milestone.updated_at = at.to_string();
    }
    Ok(id)
}

/// Delete a milestone: the row stays on disk, its tickets leave it (deleted
/// ones too: restored, they would be in one that is gone). Returns the ids of
/// the live ones.
pub fn delete(
    board: &mut Board,
    reference: &str,
    project: Option<&str>,
    actor: &str,
    at: &str,
) -> Result<(String, Vec<String>), String> {
    let milestone = named(board, reference, project)?;
    if milestone.completed_at.is_some() {
        return Err(format!(
            "milestone {} is completed; reopen it before deleting it",
            milestone.name
        ));
    }
    let (id, project_id) = (milestone.id.clone(), milestone.project_id.clone());
    let mut inside: Vec<&Ticket> = board
        .tickets
        .values()
        .filter(|ticket| ticket.milestone_ids.contains(&id))
        .collect();
    inside.sort_by_key(|ticket| key_number(ticket));
    let inside: Vec<(String, bool)> = inside
        .into_iter()
        .map(|ticket| (ticket.id.clone(), ticket.deleted_at.is_none()))
        .collect();
    for (ticket_id, _) in &inside {
        take_out(board, ticket_id, &id, &[], actor, at)?;
    }
    let milestone = board.milestones.get_mut(&id).expect("resolved id exists");
    milestone.deleted_at = Some(at.to_string());
    milestone.updated_at = at.to_string();
    let left = ids_of(board, &project_id);
    number(board, &left);
    Ok((
        id,
        inside
            .into_iter()
            .filter(|(_, live)| *live)
            .map(|(ticket_id, _)| ticket_id)
            .collect(),
    ))
}

/* ── functions ────────────────────────────────────────────────────────── */

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListInput {
    /// Only this project's (id or name). Omit for every project that is not archived.
    #[serde(default)]
    pub project: Option<String>,
    /// Include the completed ones. Default false.
    #[serde(default)]
    pub include_completed: bool,
    /// Whose days the dates are: the name of a timezone, as America/Sao_Paulo. Default UTC.
    #[serde(default)]
    pub zone: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TicketsWanted {
    /// The ones that are neither done nor canceled.
    #[default]
    Open,
    All,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetInput {
    /// The milestone's id, or its name with `project`.
    pub milestone: String,
    /// The project (id or name) whose milestone it is.
    #[serde(default)]
    pub project: Option<String>,
    /// `open` (default) lists the tickets that are not done, `all` every one.
    #[serde(default)]
    pub tickets: TicketsWanted,
    /// Whose days the dates are: the name of a timezone, as America/Sao_Paulo. Default UTC.
    #[serde(default)]
    pub zone: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateInput {
    /// The project (id or name) it is a step of.
    pub project: String,
    /// What will be true when it is over, in a few words: at most 120 characters, unique in its project (ASCII case ignored).
    pub name: String,
    /// What it is about, in Markdown; at most 20,000 characters.
    #[serde(default)]
    pub description: Option<String>,
    /// The day it is due, `YYYY-MM-DD`.
    #[serde(default)]
    pub target_at: Option<String>,
    /// The day work on it is meant to start, `YYYY-MM-DD`. Omit it to have it follow the milestone before.
    #[serde(default)]
    pub start_at: Option<String>,
    /// The milestone (id or name) it comes after; null puts it first. Omit it to put it last.
    #[serde(default, deserialize_with = "double_option")]
    pub after: Option<Option<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateInput {
    /// The milestone's id, or its name with `project`.
    pub milestone: String,
    /// The project (id or name) whose milestone it is.
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// The day it is due, `YYYY-MM-DD`, or null to clear it.
    #[serde(default, deserialize_with = "double_option")]
    pub target_at: Option<Option<String>>,
    /// The day work on it is meant to start, `YYYY-MM-DD`, or null to have it follow the milestone before.
    #[serde(default, deserialize_with = "double_option")]
    pub start_at: Option<Option<String>>,
    /// Its place in the project, from 1; the others make room.
    #[serde(default)]
    pub order: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CompleteInput {
    /// The milestone's id, or its name with `project`.
    pub milestone: String,
    /// The project (id or name) whose milestone it is.
    #[serde(default)]
    pub project: Option<String>,
    /// Where its tickets that are not done go: another open milestone of the project (id or name), or null to leave them in none. Required when there are such tickets.
    #[serde(default, deserialize_with = "double_option")]
    pub move_open_to: Option<Option<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RefInput {
    /// The milestone's id, or its name with `project`.
    pub milestone: String,
    /// The project (id or name) whose milestone it is.
    #[serde(default)]
    pub project: Option<String>,
}

/// A milestone and its days.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct DatedMilestone {
    #[serde(flatten)]
    pub milestone: MilestoneView,
    #[serde(flatten)]
    pub dates: Dates,
}

/// Milestones by project name, then in their order, with when each starts, is
/// due and lands.
pub fn dated(
    board: &Board,
    config: &KanbanConfig,
    calendar: &Calendar,
    project: Option<&str>,
    include_completed: bool,
) -> Vec<DatedMilestone> {
    let mut live: HashMap<&str, Vec<&Ticket>> = HashMap::new();
    for ticket in board.tickets.values() {
        if let (None, Some(project)) = (&ticket.deleted_at, &ticket.project_id) {
            live.entry(project).or_default().push(ticket);
        }
    }
    let stages = &config.stages();
    let wanted = list(board, project, include_completed);
    let mut rows = Vec::new();
    for steps in wanted.chunk_by(|a, b| a.project_id == b.project_id) {
        let project_id = &steps[0].project_id;
        let tickets = live.get(project_id.as_str()).map_or(&[][..], Vec::as_slice);
        // The ones left out of the answer still come before the others.
        let rules = &config.dispatch;
        let plan = schedule(board, project_id, tickets, stages, calendar, rules, None);
        for entry in &plan.entries {
            if steps.iter().any(|step| step.id == entry.milestone.id) {
                rows.push(DatedMilestone {
                    milestone: view(entry.milestone, &entry.tickets, stages),
                    dates: entry.dates(calendar),
                });
            }
        }
    }
    rows
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct MilestoneList {
    pub milestones: Vec<DatedMilestone>,
    pub count: u64,
    /// Only when `zone` was given: its clock, for a reader that knows no timezones. Each is `[from_ms, minutes]`: from that instant on (epoch ms), clocks are that many minutes ahead of UTC, behind it below 0. The first holds at the oldest instant here (and before it); then one for each change, up to a year after now or after the newest instant here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offsets: Option<Vec<Offset>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct MilestoneGet {
    #[serde(flatten)]
    pub milestone: DatedMilestone,
    /// Its tickets, by number.
    pub tickets: Vec<TicketBrief>,
    /// Only when `zone` was given: its clock, for a reader that knows no timezones. Each is `[from_ms, minutes]`: from that instant on (epoch ms), clocks are that many minutes ahead of UTC, behind it below 0. The first holds at the oldest instant here (and before it); then one for each change, up to a year after now or after the newest instant here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offsets: Option<Vec<Offset>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Completed {
    pub milestone: MilestoneView,
    /// The tickets that were not done and left the milestone.
    pub moved: Vec<TicketBrief>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct MilestoneDeleted {
    pub deleted: bool,
    /// The tickets that were in it.
    pub tickets: Vec<TicketBrief>,
}

fn briefs(board: &Board, ids: &[String]) -> Vec<TicketBrief> {
    ids.iter()
        .map(|id| board::brief(&board.tickets[id]))
        .collect()
}

/// Completing, reopening and deleting are a person's: refuse them inside an
/// agent's turn, whatever the permissions it runs with.
pub fn person_only(what: &str) -> Result<(), String> {
    match crate::session_links::caller() {
        None => Ok(()),
        Some(_) => Err(format!(
            "{PERSON_ONLY}: only a person {what} a milestone; say in a comment or in your answer that it is ready for them"
        )),
    }
}

fn calendar(zone: Option<&str>) -> Result<Calendar, Error> {
    let zone = days::zone(zone).map_err(Error::Handler)?;
    Ok(Calendar::new(chrono::Utc::now(), zone))
}

pub async fn milestone_list(ctx: Arc<Ctx>, input: ListInput) -> Result<MilestoneList, Error> {
    let config = config_snapshot(&ctx.config);
    let board = ctx.store.read().await.map_err(Error::Handler)?;
    let calendar = calendar(input.zone.as_deref())?;
    list_view(&board, &config, &input, &calendar)
}

pub fn list_view(
    board: &Board,
    config: &KanbanConfig,
    input: &ListInput,
    calendar: &Calendar,
) -> Result<MilestoneList, Error> {
    let project = match trimmed(input.project.as_deref()) {
        None => None,
        Some(reference) => Some(
            find_project(board, &reference)
                .ok_or_else(|| Error::Handler(format!("project not found: {reference}")))?
                .id
                .clone(),
        ),
    };
    let milestones = dated(
        board,
        config,
        calendar,
        project.as_deref(),
        input.include_completed,
    );
    Ok(MilestoneList {
        count: milestones.len() as u64,
        offsets: calendar.offsets(input.zone.as_deref(), &milestones),
        milestones,
    })
}

pub async fn milestone_get(ctx: Arc<Ctx>, input: GetInput) -> Result<MilestoneGet, Error> {
    let config = config_snapshot(&ctx.config);
    let board = ctx.store.read().await.map_err(Error::Handler)?;
    let calendar = calendar(input.zone.as_deref())?;
    get_view(&board, &config, &input, &calendar)
}

pub fn get_view(
    board: &Board,
    config: &KanbanConfig,
    input: &GetInput,
    calendar: &Calendar,
) -> Result<MilestoneGet, Error> {
    let id = named(board, &input.milestone, input.project.as_deref())
        .map_err(refused)?
        .id
        .clone();
    let stages = config.stages();
    let project_id = board.milestones[&id].project_id.as_str();
    let milestone = dated(board, config, calendar, Some(project_id), true)
        .into_iter()
        .find(|dated| dated.milestone.milestone.id == id)
        .ok_or_else(|| Error::Handler(format!("milestone not found: {}", input.milestone)))?;
    let mut tickets: Vec<&Ticket> = members(board).remove(id.as_str()).unwrap_or_default();
    tickets.sort_by_key(|ticket| key_number(ticket));
    let mut view = MilestoneGet {
        milestone,
        offsets: None,
        tickets: tickets
            .into_iter()
            .filter(|ticket| {
                input.tickets == TicketsWanted::All || stages.of(&ticket.status).is_open()
            })
            .map(board::brief)
            .collect(),
    };
    view.offsets = calendar.offsets(input.zone.as_deref(), &view);
    Ok(view)
}

pub async fn milestone_create(ctx: Arc<Ctx>, input: CreateInput) -> Result<MilestoneView, Error> {
    let fields = MilestoneFields {
        name: Some(input.name),
        description: input.description,
        target_at: input.target_at.map(Some),
        start_at: input.start_at.map(Some),
    };
    let outcome = write(&ctx, "ticket.updated", |board, context, at| {
        let after = input.after.as_ref().map(Option::as_deref);
        let id = create(board, &input.project, &fields, after, at)?;
        Ok(Outcome::silent(view_of(board, &id, context)))
    })
    .await?;
    Ok(outcome.result)
}

pub async fn milestone_update(ctx: Arc<Ctx>, input: UpdateInput) -> Result<MilestoneView, Error> {
    let fields = MilestoneFields {
        name: input.name,
        description: input.description,
        target_at: input.target_at,
        start_at: input.start_at,
    };
    let outcome = write(&ctx, "ticket.updated", |board, context, at| {
        let id = update(
            board,
            &input.milestone,
            input.project.as_deref(),
            &fields,
            input.order,
            at,
        )?;
        Ok(Outcome::silent(view_of(board, &id, context)))
    })
    .await?;
    Ok(outcome.result)
}

pub async fn milestone_complete(ctx: Arc<Ctx>, input: CompleteInput) -> Result<Completed, Error> {
    person_only("completes").map_err(refused)?;
    let outcome = write(&ctx, "ticket.updated", |board, context, at| {
        let (id, moved) = complete(
            board,
            &input.milestone,
            input.project.as_deref(),
            input.move_open_to.clone(),
            &crate::store::default_actor(),
            context,
            at,
        )?;
        Ok(Outcome {
            result: Completed {
                milestone: view_of(board, &id, context),
                moved: briefs(board, &moved),
            },
            tickets: views(board, context, &moved),
            comment: None,
        })
    })
    .await?;
    Ok(outcome.result)
}

pub async fn milestone_reopen(ctx: Arc<Ctx>, input: RefInput) -> Result<MilestoneView, Error> {
    person_only("reopens").map_err(refused)?;
    let outcome = write(&ctx, "ticket.updated", |board, context, at| {
        let id = reopen(board, &input.milestone, input.project.as_deref(), at)?;
        Ok(Outcome::silent(view_of(board, &id, context)))
    })
    .await?;
    Ok(outcome.result)
}

pub async fn milestone_delete(ctx: Arc<Ctx>, input: RefInput) -> Result<MilestoneDeleted, Error> {
    person_only("deletes").map_err(refused)?;
    let outcome = write(&ctx, "ticket.updated", |board, context, at| {
        let (_, tickets) = delete(
            board,
            &input.milestone,
            input.project.as_deref(),
            &crate::store::default_actor(),
            at,
        )?;
        Ok(Outcome {
            result: MilestoneDeleted {
                deleted: true,
                tickets: briefs(board, &tickets),
            },
            tickets: views(board, context, &tickets),
            comment: None,
        })
    })
    .await?;
    Ok(outcome.result)
}
