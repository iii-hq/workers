//! Pure board operations: everything a `kanban::*` function does to the
//! in-memory [`Board`] before the store writes it back. No I/O, no engine —
//! this is the module the tests exercise directly.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use indexmap::IndexMap;

use crate::after::{self, Tied};
use crate::config::{Column, KanbanConfig};
use crate::criteria::{self, CriteriaCount, CriterionInput};
use crate::members::owner_of;
use crate::milestones::{self, MilestoneRef};
use crate::progress::{self, PlanCount};
use crate::stages::{Stage, Stages};
use crate::store::{
    Activity, Board, Change, Claim, Comment, Extra, Pill, Plan, Project, Refused, Release, Ticket,
    default_actor,
};
use crate::working::{AtWork, Moment};

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// The timestamp of the next write, taken under the store lock: the clock
/// (`now_ms`, Unix milliseconds), or 1 ms past the newest `updated_at` on the
/// board when the clock has not moved past it (same millisecond, or stepped
/// back). Every write to a ticket, to its plan or to a milestone therefore
/// carries a strictly greater `updated_at`, which the console uses as the
/// ticket's version, and which tells a changed milestone from a moved one.
pub fn next_at(board: &Board, now_ms: i64) -> String {
    let newest = board
        .tickets
        .values()
        .map(|ticket| &ticket.updated_at)
        .chain(board.plans.values().map(|plan| &plan.at))
        .chain(board.milestones.values().map(|step| &step.updated_at))
        .filter_map(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(|updated| updated.timestamp_millis())
        .max();
    let ms = newest.map_or(now_ms, |newest| now_ms.max(newest + 1));
    chrono::DateTime::from_timestamp_millis(ms)
        .expect("a parsed RFC 3339 year plus 1 ms is in range")
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// The slice of configuration a mutation needs.
#[derive(Debug, Clone)]
pub struct BoardContext {
    pub prefix: String,
    pub default_status: String,
    /// The column that counts as done (progress, releases, subtasks).
    pub done_status: String,
    /// The column that counts as canceled: out of progress and release totals.
    pub canceled_status: Option<String>,
    pub columns: Vec<Column>,
    pub priorities: Vec<String>,
}

impl From<&KanbanConfig> for BoardContext {
    fn from(config: &KanbanConfig) -> Self {
        Self {
            prefix: config.id_prefix.clone(),
            default_status: config.default_status.clone(),
            done_status: config.done_status.clone(),
            canceled_status: config.canceled_status.clone(),
            columns: config.columns.clone(),
            priorities: config.priorities.clone(),
        }
    }
}

impl BoardContext {
    /// True for a ticket in the canceled column.
    pub fn is_canceled(&self, status: &str) -> bool {
        self.canceled_status.as_deref() == Some(status)
    }

    fn has_column(&self, id: &str) -> bool {
        self.columns.iter().any(|column| column.id == id)
    }

    fn position(&self, status: &str) -> Option<usize> {
        self.columns.iter().position(|column| column.id == status)
    }

    /// The column of this board that a status of another one is: the same,
    /// or the one new tickets land in.
    pub fn like(&self, status: &str) -> String {
        if self.has_column(status) {
            status.to_string()
        } else {
            self.default_status.clone()
        }
    }

    /// Done or canceled: nobody works on it any more.
    fn is_closed(&self, status: &str) -> bool {
        self.done_status == status || self.is_canceled(status)
    }

    /// What each column means; asked once for a pass over many tickets.
    pub fn stages(&self) -> Stages {
        Stages::of_columns(
            &self.columns,
            &self.done_status,
            self.canceled_status.as_deref(),
        )
    }
}

/// The board-card projection of a ticket.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TicketSummary {
    pub id: String,
    pub key: String,
    pub title: String,
    pub status: String,
    pub priority: String,
    pub assignee: Option<String>,
    /// On a team board, the member whose agent the assignee is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee_owner: Option<String>,
    pub labels: Vec<String>,
    pub pills: Vec<Pill>,
    pub order: u64,
    pub created_at: String,
    pub updated_at: String,
    pub deleted_at: Option<String>,
    pub comment_count: u64,
    pub parent_id: Option<String>,
    pub project_id: Option<String>,
    pub release_id: Option<String>,
    pub open_questions: u64,
    /// The milestones the ticket is in, all of its project.
    #[serde(default)]
    pub milestone_ids: Vec<String>,
    /// The day it should be done, `YYYY-MM-DD`.
    #[serde(default)]
    pub due_at: Option<String>,
    /// When it entered done; null while it is not done.
    #[serde(default)]
    pub done_at: Option<String>,
    /// How many of its criteria are met.
    #[serde(default)]
    pub criteria: CriteriaCount,
    /// How far its plan is, and what is being done now; null without a plan.
    #[serde(default)]
    pub plan: Option<PlanCount>,
    /// Ids of the tickets it comes after, in the order they were set, deleted ones too; absent when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after_ids: Vec<String>,
    /// Those tickets, without the deleted ones: it waits while one is not `done`. It only informs; absent when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<Tied>,
    /// The agent session at work on it now; null when none is. Only on the rows of kanban::board::get and kanban::ticket::list: absent elsewhere, and in an event, which says nothing about it.
    #[serde(
        default,
        deserialize_with = "crate::functions::double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub working: Option<Option<AtWork>>,
}

/// When a ticket last changed, its plan included: what a reader has of it is
/// older or newer than this.
pub fn changed_at<'a>(ticket: &'a Ticket, plan: Option<&'a Plan>) -> &'a str {
    plan.map_or("", |plan| plan.at.as_str())
        .max(ticket.updated_at.as_str())
}

/// `plan` is the ticket's own ([`Board::plans`]), and `after` what it comes
/// after ([`after::after`]).
pub fn summarize(ticket: &Ticket, plan: Option<&Plan>, after: Vec<Tied>) -> TicketSummary {
    TicketSummary {
        after_ids: ticket.after_ids.clone(),
        after: after.into_iter().map(Tied::short).collect(),
        criteria: criteria::count(&ticket.criteria),
        plan: plan.filter(|plan| !plan.is_empty()).map(progress::count),
        working: None,
        open_questions: crate::questions::open_questions(ticket),
        id: ticket.id.clone(),
        key: ticket.key.clone(),
        title: ticket.title.clone(),
        status: ticket.status.clone(),
        priority: ticket.priority.clone(),
        assignee: ticket.assignee.clone(),
        assignee_owner: ticket.assignee_owner.clone(),
        labels: ticket.labels.clone(),
        pills: ticket.pills.clone(),
        order: ticket.order,
        created_at: ticket.created_at.clone(),
        updated_at: changed_at(ticket, plan).to_string(),
        deleted_at: ticket.deleted_at.clone(),
        comment_count: ticket.comments.len() as u64,
        parent_id: ticket.parent_id.clone(),
        project_id: ticket.project_id.clone(),
        release_id: ticket.release_id.clone(),
        milestone_ids: ticket.milestone_ids.clone(),
        due_at: ticket.due_at.clone(),
        done_at: ticket.done_at.clone(),
    }
}

/// A ticket in short: what a parent shows for each child and a child for its
/// parent, and what a project or release page lists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Brief {
    pub id: String,
    pub key: String,
    pub title: String,
    pub status: String,
    pub priority: String,
    pub assignee: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee_owner: Option<String>,
    pub deleted_at: Option<String>,
    pub project_id: Option<String>,
    pub release_id: Option<String>,
    pub open_questions: u64,
}

pub fn relation_brief(ticket: &Ticket) -> Brief {
    Brief {
        open_questions: crate::questions::open_questions(ticket),
        id: ticket.id.clone(),
        key: ticket.key.clone(),
        title: ticket.title.clone(),
        status: ticket.status.clone(),
        priority: ticket.priority.clone(),
        assignee: ticket.assignee.clone(),
        assignee_owner: ticket.assignee_owner.clone(),
        deleted_at: ticket.deleted_at.clone(),
        project_id: ticket.project_id.clone(),
        release_id: ticket.release_id.clone(),
    }
}

/// Live children in the done column over live children that are not canceled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Progress {
    pub done: u64,
    pub total: u64,
}

/// Every ticket a function returns or an event carries: the stored ticket plus
/// its relations, derived from the board at the moment of the read or write.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TicketView {
    #[serde(flatten)]
    pub ticket: Ticket,
    /// The parent, deleted or not; `null` for a ticket that is not a subtask.
    pub parent: Option<Brief>,
    /// Live subtasks by ticket number.
    pub children: Vec<Brief>,
    pub progress: Progress,
    pub open_questions: u64,
    /// The milestones of `milestone_ids`, by name.
    #[serde(default)]
    pub milestones: Vec<MilestoneRef>,
    /// The steps an agent says it will take, and what it is doing now; null without a plan.
    #[serde(default)]
    pub plan: Option<Plan>,
    /// The tickets of `after_ids`, without the deleted ones: it waits while one is not `done`. It only informs.
    #[serde(default)]
    pub after: Vec<Tied>,
}

/// Live subtasks of `parent_id`, by ticket number.
pub fn live_children<'a>(board: &'a Board, parent_id: &str) -> Vec<&'a Ticket> {
    let mut rows: Vec<&Ticket> = board
        .tickets
        .values()
        .filter(|ticket| {
            ticket.deleted_at.is_none() && ticket.parent_id.as_deref() == Some(parent_id)
        })
        .collect();
    // ponytail: linear scan per view; index parent -> children if boards reach tens of thousands of tickets.
    rows.sort_by_key(|ticket| (key_number(ticket), ticket.key.clone()));
    rows
}

pub fn ticket_view(board: &Board, ticket: &Ticket, context: &BoardContext) -> TicketView {
    let children = live_children(board, &ticket.id);
    let plan = board.plans.get(&ticket.id);
    TicketView {
        open_questions: crate::questions::open_questions(ticket),
        parent: ticket
            .parent_id
            .as_deref()
            .and_then(|id| board.tickets.get(id))
            .map(relation_brief),
        progress: Progress {
            done: children
                .iter()
                .filter(|child| child.status == context.done_status)
                .count() as u64,
            total: children
                .iter()
                .filter(|child| !context.is_canceled(&child.status))
                .count() as u64,
        },
        children: children.into_iter().map(relation_brief).collect(),
        milestones: milestones::refs(board, &ticket.milestone_ids),
        ticket: Ticket {
            updated_at: changed_at(ticket, plan).to_string(),
            ..ticket.clone()
        },
        plan: plan.and_then(Plan::shown),
        after: after::after(board, ticket, &context.stages()),
    }
}

/// The view of a ticket as it is on the board now; `None` for an unknown id.
pub fn view_of(board: &Board, id: &str, context: &BoardContext) -> Option<TicketView> {
    let ticket = board.tickets.get(id)?;
    Some(ticket_view(board, ticket, context))
}

/// A release as a `release_id` arg sees it, or a project as a `project_id` one
/// does: its id and its name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntityRef {
    pub id: String,
    pub name: String,
}

/// The projects a write put `ticket` in or took it out of, as [`event_releases`]
/// tells its releases.
pub fn event_projects(board: &Board, ticket: &Ticket, at: &str) -> Vec<EntityRef> {
    let current = ticket
        .project_id
        .as_deref()
        .and_then(|id| board.projects.get(id));
    let left = names_left(ticket, "project", at)
        .filter_map(|name| board.projects.values().find(|project| project.name == name));
    current
        .into_iter()
        .chain(left)
        .map(|project| EntityRef {
            id: project.id.clone(),
            name: project.name.clone(),
        })
        .collect()
}

/// The names `field` had before the write made at `at`.
fn names_left<'a>(
    ticket: &'a Ticket,
    field: &'a str,
    at: &'a str,
) -> impl Iterator<Item = &'a str> {
    ticket
        .activity
        .iter()
        .filter(move |entry| entry.at == at)
        .flat_map(|entry| entry.changes.iter().flatten())
        .filter(move |change| change.field == field)
        .filter_map(|change| change.from.as_str())
}

/// The releases a write put `ticket` in or took it out of: its current
/// release, and the release named by `from` in the `release` changes the write
/// at `at` recorded (names are unique, so the name finds the id). Activity of
/// earlier writes is ignored: a reorder records none, and the ticket must not
/// announce a release it left long ago. A `kanban::on-change` observer with a
/// `release_id` arg matches any of them.
pub fn event_releases(board: &Board, ticket: &Ticket, at: &str) -> Vec<EntityRef> {
    let current = ticket
        .release_id
        .as_deref()
        .and_then(|id| board.releases.get(id));
    let left = names_left(ticket, "release", at)
        .filter_map(|name| board.releases.values().find(|release| release.name == name));
    current
        .into_iter()
        .chain(left)
        .map(|release| EntityRef {
            id: release.id.clone(),
            name: release.name.clone(),
        })
        .collect()
}

/// A ticket as an answer about many of them names it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TicketRef {
    pub id: String,
    pub key: String,
    pub title: String,
    /// Column id.
    pub status: String,
    /// What its column means.
    pub stage: Stage,
    pub priority: String,
    pub assignee: Option<String>,
    pub criteria: CriteriaCount,
}

impl TicketRef {
    pub fn of(ticket: &Ticket, stages: &Stages) -> Self {
        Self {
            id: ticket.id.clone(),
            key: ticket.key.clone(),
            title: ticket.title.clone(),
            status: ticket.status.clone(),
            stage: stages.of(&ticket.status),
            priority: ticket.priority.clone(),
            assignee: ticket.assignee.clone(),
            criteria: criteria::count(&ticket.criteria),
        }
    }
}

/// The compact projection: what an agent needs to recognise a ticket in a
/// list (`compact: true` on `kanban::board::get` / `kanban::ticket::list`).
/// About a third of a summary's size — no timestamps, labels or order. It
/// carries the uuid as well as the key, so a row can be passed straight to
/// a write without a lookup.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TicketBrief {
    pub id: String,
    pub key: String,
    pub title: String,
    pub status: String,
    pub priority: String,
    pub assignee: Option<String>,
    pub comment_count: u64,
    pub open_questions: u64,
}

/// One list row: the summary by default, the brief when `compact` was asked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum TicketRow {
    Summary(Box<TicketSummary>),
    Brief(TicketBrief),
}

pub fn brief(ticket: &Ticket) -> TicketBrief {
    TicketBrief {
        open_questions: crate::questions::open_questions(ticket),
        id: ticket.id.clone(),
        key: ticket.key.clone(),
        title: ticket.title.clone(),
        status: ticket.status.clone(),
        priority: ticket.priority.clone(),
        assignee: ticket.assignee.clone(),
        comment_count: ticket.comments.len() as u64,
    }
}

/// [`summarize`] of a ticket on the board.
pub fn summary_of(board: &Board, ticket: &Ticket, stages: &Stages) -> TicketSummary {
    let after = after::after(board, ticket, stages);
    summarize(ticket, board.plans.get(&ticket.id), after)
}

pub fn row(board: &Board, ticket: &Ticket, compact: bool, stages: &Stages) -> TicketRow {
    if compact {
        TicketRow::Brief(brief(ticket))
    } else {
        TicketRow::Summary(Box::new(summary_of(board, ticket, stages)))
    }
}

/// [`row`] with who works on the ticket at `moment`.
pub fn row_at(
    board: &Board,
    ticket: &Ticket,
    compact: bool,
    stages: &Stages,
    moment: &Moment,
) -> TicketRow {
    let mut row = row(board, ticket, compact, stages);
    if let TicketRow::Summary(summary) = &mut row {
        summary.working = Some(moment.on(&ticket.id).map(AtWork::from));
    }
    row
}

pub(crate) fn trimmed(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// A name on one line, trimmed: breaks and other control characters are a space. The spaces between words stay as they
/// were typed.
pub(crate) fn name_line(raw: &str) -> Cow<'_, str> {
    let breaks = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    let raw = raw.trim();
    if !raw.contains(breaks) {
        return Cow::Borrowed(raw);
    }
    let words = raw.split(breaks).map(str::trim);
    Cow::Owned(
        words
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// Whether two names are the same: on one line, ASCII case ignored.
pub(crate) fn same_name(a: &str, b: &str) -> bool {
    name_line(a).eq_ignore_ascii_case(&name_line(b))
}

/// A day as `YYYY-MM-DD`, a real one of the calendar; blank is none. `field`
/// is the name the caller knows it by.
pub(crate) fn clean_day(field: &str, raw: &str) -> Result<Option<String>, String> {
    let Some(raw) = trimmed(Some(raw)) else {
        return Ok(None);
    };
    match chrono::NaiveDate::parse_from_str(&raw, "%Y-%m-%d") {
        Ok(day) if day.to_string() == raw => Ok(Some(raw)),
        _ => Err(format!("{field} must be a date as YYYY-MM-DD, got {raw}")),
    }
}

pub(crate) fn actor_or_user(actor: Option<&str>) -> String {
    trimmed(actor).unwrap_or_else(default_actor)
}

/// Trimmed pills; one with no text is dropped.
fn clean_pills(pills: &[Pill]) -> Vec<Pill> {
    pills
        .iter()
        .map(|pill| Pill {
            icon: pill.icon.trim().to_string(),
            text: pill.text.trim().to_string(),
            extra: Extra::new(),
        })
        .filter(|pill| !pill.text.is_empty())
        .collect()
}

/// Trimmed, non-empty labels; a repeat in any ASCII case is dropped, the first spelling stays.
fn clean_labels(labels: &[String]) -> Vec<String> {
    let mut clean: Vec<String> = Vec::new();
    for label in labels.iter().filter_map(|label| trimmed(Some(label))) {
        // ponytail: linear scan; a ticket carries a handful of labels.
        if !clean.iter().any(|seen| seen.eq_ignore_ascii_case(&label)) {
            clean.push(label);
        }
    }
    clean
}

/// Resolve the internal uuid or the human key (case-insensitive) to the
/// ticket's id in the map.
pub(crate) fn resolve_id(board: &Board, id_or_key: &str) -> Option<String> {
    let wanted = id_or_key.trim();
    if wanted.is_empty() {
        return None;
    }
    if board.tickets.contains_key(wanted) {
        return Some(wanted.to_string());
    }
    let folded = wanted.to_lowercase();
    let is = |key: &String| key.to_lowercase() == folded;
    let mut tickets = board.tickets.values();
    tickets
        .clone()
        .find(|ticket| is(&ticket.key))
        .or_else(|| tickets.find(|ticket| ticket.former_keys.iter().any(is)))
        .map(|ticket| ticket.id.clone())
}

pub fn find_ticket<'a>(board: &'a Board, id_or_key: &str) -> Option<&'a Ticket> {
    resolve_id(board, id_or_key).and_then(|id| board.tickets.get(&id))
}

pub(crate) fn find_ticket_mut<'a>(board: &'a mut Board, id_or_key: &str) -> Option<&'a mut Ticket> {
    let id = resolve_id(board, id_or_key)?;
    board.tickets.get_mut(&id)
}

/// A project or release by id (ASCII case ignored), else by name (trimmed,
/// ASCII case ignored; names are unique per kind).
pub(crate) fn find_entity<'a, T>(
    entities: &'a IndexMap<String, T>,
    reference: &str,
    name: fn(&T) -> &str,
) -> Option<&'a T> {
    let wanted = reference.trim();
    if wanted.is_empty() {
        return None;
    }
    entities
        .get(wanted)
        .or_else(|| {
            entities
                .iter()
                .find_map(|(id, entity)| id.eq_ignore_ascii_case(wanted).then_some(entity))
        })
        .or_else(|| {
            entities
                .values()
                .find(|entity| same_name(name(entity), wanted))
        })
}

pub fn find_project<'a>(board: &'a Board, reference: &str) -> Option<&'a Project> {
    find_entity(&board.projects, reference, |project| &project.name)
}

pub(crate) fn find_release<'a>(board: &'a Board, reference: &str) -> Option<&'a Release> {
    find_entity(&board.releases, reference, |release| &release.name)
}

pub(crate) fn by_order(a: &Ticket, b: &Ticket) -> std::cmp::Ordering {
    a.order
        .cmp(&b.order)
        .then_with(|| a.created_at.cmp(&b.created_at))
}

#[derive(Debug, Clone, Default)]
pub struct TicketFilter {
    /// Column id.
    pub status: Option<String>,
    /// Agent profile id; `Some("")` matches unassigned tickets.
    pub assignee: Option<String>,
    pub include_deleted: bool,
    /// Only tickets that changed, or whose plan did, after this ISO timestamp.
    pub updated_since: Option<String>,
    /// Parent ticket (uuid or key); `Some("")` matches tickets that are not subtasks.
    pub parent_id: Option<String>,
    /// Project (id or name); `Some("")` matches tickets in no project.
    pub project_id: Option<String>,
    /// Release (id or name); `Some("")` matches tickets in no release.
    pub release_id: Option<String>,
    /// Milestone id; `Some("")` matches tickets in no milestone.
    pub milestone_id: Option<String>,
    /// Tickets skipped (after the sort) before `limit`: the next page starts here.
    pub offset: Option<usize>,
    pub limit: Option<usize>,
}

/// One relation filter resolved against the board: outer `None` = no filter,
/// `Some(None)` = an unknown reference (matches nothing), `Some(Some(id))` =
/// the id the ticket's relation must equal (`""` = no relation).
type Facet = Option<Option<String>>;

fn facet(wanted: Option<&str>, resolve: impl Fn(&str) -> Option<String>) -> Facet {
    let wanted = wanted.map(str::trim)?;
    Some(if wanted.is_empty() {
        Some(String::new())
    } else {
        resolve(wanted)
    })
}

fn facet_matches(facet: &Facet, value: Option<&str>) -> bool {
    match facet {
        None => true,
        Some(None) => false,
        Some(Some(id)) => value.unwrap_or_default() == id,
    }
}

pub fn list_tickets<'a>(board: &'a Board, filter: &TicketFilter) -> Vec<&'a Ticket> {
    let status = filter.status.as_deref().map(str::trim).unwrap_or_default();
    let assignee = filter.assignee.as_deref().map(str::trim);
    let milestone = filter.milestone_id.as_deref().map(str::trim);
    let since = trimmed(filter.updated_since.as_deref());
    let parent = facet(filter.parent_id.as_deref(), |wanted| {
        resolve_id(board, wanted)
    });
    let project = facet(filter.project_id.as_deref(), |wanted| {
        find_project(board, wanted).map(|project| project.id.clone())
    });
    let release = facet(filter.release_id.as_deref(), |wanted| {
        find_release(board, wanted).map(|release| release.id.clone())
    });
    let mut rows: Vec<&Ticket> = board
        .tickets
        .values()
        .filter(|ticket| filter.include_deleted || ticket.deleted_at.is_none())
        .filter(|ticket| status.is_empty() || ticket.status == status)
        .filter(|ticket| match assignee {
            None => true,
            Some(wanted) => ticket.assignee.as_deref().unwrap_or_default() == wanted,
        })
        .filter(|ticket| {
            since
                .as_deref()
                .is_none_or(|since| changed_at(ticket, board.plans.get(&ticket.id)) > since)
        })
        .filter(|ticket| facet_matches(&parent, ticket.parent_id.as_deref()))
        .filter(|ticket| facet_matches(&project, ticket.project_id.as_deref()))
        .filter(|ticket| facet_matches(&release, ticket.release_id.as_deref()))
        .filter(|ticket| match milestone {
            None => true,
            Some("") => ticket.milestone_ids.is_empty(),
            Some(wanted) => ticket.milestone_ids.iter().any(|id| id == wanted),
        })
        .collect();
    rows.sort_by(|a, b| by_order(a, b));
    page(rows, filter.offset, filter.limit)
}

/// One page of `rows`: skip `offset`, then keep at most `limit` (none or 0 =
/// the rest). An offset past the end is an empty page.
pub fn page<T>(rows: Vec<T>, offset: Option<usize>, limit: Option<usize>) -> Vec<T> {
    let rest = rows.into_iter().skip(offset.unwrap_or(0));
    match limit.filter(|limit| *limit > 0) {
        Some(limit) => rest.take(limit).collect(),
        None => rest.collect(),
    }
}

/// How well a ticket matches a search query; lower is better, `None` is no
/// match. Keys win (`KAN-12`, `kan-1`, `12`, `#12`), then the title (whole
/// prefix, every query word starting a title word, substring), then the
/// description and labels.
fn search_tier(ticket: &Ticket, query: &str) -> Option<u8> {
    let key = ticket.key.to_lowercase();
    let number = key.rsplit_once('-').map(|(_, number)| number).unwrap_or("");
    let digits = query.strip_prefix('#').unwrap_or(query);
    let is_number = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
    if key == query || (is_number && number == digits) {
        return Some(0);
    }
    if key.starts_with(query) || (is_number && number.starts_with(digits)) {
        return Some(1);
    }
    if let Some(tier) = name_tier(&ticket.title, query) {
        return Some(tier);
    }
    let in_labels = ticket
        .labels
        .iter()
        .any(|label| label.to_lowercase().contains(query));
    if in_labels || ticket.description.to_lowercase().contains(query) {
        return Some(5);
    }
    None
}

/// The part of [`search_tier`] that reads a title or a name, from 2 (it starts
/// with the query, lowercased) to 4 (the query is somewhere in it).
pub(crate) fn name_tier(name: &str, query: &str) -> Option<u8> {
    let title = name.to_lowercase();
    if title.starts_with(query) {
        return Some(2);
    }
    let words: Vec<&str> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let mut terms = query.split_whitespace().peekable();
    if terms.peek().is_some() && terms.all(|term| words.iter().any(|word| word.starts_with(term))) {
        return Some(3);
    }
    title.contains(query).then_some(4)
}

/// Live tickets matching `query` (case-insensitive), best first, the most
/// recently updated first within a tier. An empty query lists the most
/// recently updated tickets.
pub fn search_tickets<'a>(board: &'a Board, query: &str, limit: usize) -> Vec<&'a Ticket> {
    let query = query.trim().to_lowercase();
    let mut hits: Vec<(u8, &Ticket)> = board
        .tickets
        .values()
        .filter(|ticket| ticket.deleted_at.is_none())
        .filter_map(|ticket| {
            if query.is_empty() {
                Some((0, ticket))
            } else {
                search_tier(ticket, &query).map(|tier| (tier, ticket))
            }
        })
        .collect();
    hits.sort_by(|(a_tier, a), (b_tier, b)| {
        a_tier
            .cmp(b_tier)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.key.cmp(&b.key))
    });
    hits.truncate(limit);
    hits.into_iter().map(|(_, ticket)| ticket).collect()
}

/// Combining marks are part of the word they modify: `c` + U+0327 blocks a key like `ç` does.
// ponytail: the five main combining blocks; marks of other scripts rely on `is_alphanumeric` (Other_Alphabetic), a full \p{M} table would need a crate.
fn is_combining_mark(c: char) -> bool {
    matches!(
        c,
        '\u{300}'..='\u{36F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{FE20}'..='\u{FE2F}'
    )
}

/// Lowercased `<prefix>-` heads of every key on the board plus the configured
/// prefix: a ticket keeps the prefix it was numbered with when `id_prefix`
/// changes, so the configured one alone loses the links to older tickets.
fn key_heads(board: &Board, configured: &str) -> HashSet<String> {
    let configured = format!("{}-", configured.to_ascii_lowercase());
    board
        .tickets
        .values()
        .filter_map(|ticket| ticket.key.rsplit_once('-'))
        .map(|(prefix, _)| format!("{}-", prefix.to_ascii_lowercase()))
        .chain(std::iter::once(configured))
        .collect()
}

/// Where `text` writes a key as `<head><digits>` (`heads` lowercased, like
/// [`key_heads`]): the byte range of each, case-insensitive. Same boundary as
/// the UI's link rewriter: the characters around a key must not be a Unicode
/// letter, digit or combining mark, `/` or `-`, so `KAN-12` is not found
/// inside `KAN-120`, `KAN-12x`, `XKAN-12`, `fix/KAN-12-login`, `KAN-12-2` or
/// a `.../browse/KAN-12` URL.
fn cited_in(text: &str, heads: &HashSet<String>) -> Vec<std::ops::Range<usize>> {
    let is_word = |c: char| c.is_alphanumeric() || is_combining_mark(c) || c == '/' || c == '-';
    // ASCII-only: keeps byte offsets and leaves accented letters intact (the prefix is ASCII).
    let text = text.to_ascii_lowercase();
    let mut found = Vec::new();
    for head in heads {
        for (at, _) in text.match_indices(head.as_str()) {
            let rest = &text[at + head.len()..];
            let digits = rest
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len());
            if digits > 0
                && !text[..at].chars().next_back().is_some_and(is_word)
                && !rest[digits..].chars().next().is_some_and(is_word)
            {
                found.push(at..at + head.len() + digits);
            }
        }
    }
    found.sort_by_key(|range| range.start);
    found
}

/// Lowercased keys (`kan-12`) the ticket cites in its title, description or
/// comments.
fn cited_keys(ticket: &Ticket, heads: &HashSet<String>) -> HashSet<String> {
    [&ticket.title, &ticket.description]
        .into_iter()
        .chain(ticket.comments.iter().map(|comment| &comment.body))
        .flat_map(|text| {
            cited_in(text, heads)
                .into_iter()
                .map(|range| text[range].to_ascii_lowercase())
        })
        .collect()
}

/// The distinct prefixes of the keys on the board and the one new tickets
/// get, in upper case.
pub fn key_prefixes(board: &Board, configured: &str) -> Vec<String> {
    let mut prefixes: Vec<String> = key_heads(board, configured)
        .into_iter()
        .map(|head| head.trim_end_matches('-').to_ascii_uppercase())
        .collect();
    prefixes.sort();
    prefixes
}

/// Write the new key wherever a ticket's texts cite an old one (`keys`: old
/// key, lowercased, to new).
pub fn rewrite_keys(ticket: &mut Ticket, keys: &HashMap<String, String>) {
    let heads: HashSet<String> = keys
        .keys()
        .filter_map(|key| key.rsplit_once('-'))
        .map(|(prefix, _)| format!("{prefix}-"))
        .collect();
    let criteria = ticket.criteria.iter_mut().map(|line| &mut line.text);
    let texts = [&mut ticket.title, &mut ticket.description]
        .into_iter()
        .chain(ticket.comments.iter_mut().map(|comment| &mut comment.body))
        .chain(criteria);
    for text in texts {
        for range in cited_in(text, &heads).into_iter().rev() {
            if let Some(key) = keys.get(&text[range.clone()].to_ascii_lowercase()) {
                text.replace_range(range, key);
            }
        }
    }
}

/// Number every ticket under `prefix`, keeping its number and what it was
/// called in `former_keys`; the texts follow. Returns how many changed.
pub fn rekey(board: &mut Board, prefix: &str) -> usize {
    let numbers = board.tickets.values().map(key_number);
    let highest = numbers.filter(|number| *number != u64::MAX).max();
    board.next_number = board
        .next_number
        .max(highest.map_or(1, |highest| highest + 1));
    let mut taken: HashSet<u64> = HashSet::new();
    let mut keys: HashMap<String, String> = HashMap::new();
    for ticket in board.tickets.values_mut() {
        // Two prefixes on one board can share a number.
        let mut number = key_number(ticket);
        if number == u64::MAX || !taken.insert(number) {
            number = board.next_number;
            board.next_number += 1;
            taken.insert(number);
        }
        let key = format!("{prefix}-{number}");
        if key == ticket.key {
            continue;
        }
        keys.insert(ticket.key.to_ascii_lowercase(), key.clone());
        ticket
            .former_keys
            .push(std::mem::replace(&mut ticket.key, key));
    }
    if !keys.is_empty() {
        for ticket in board.tickets.values_mut() {
            rewrite_keys(ticket, &keys);
        }
    }
    keys.len()
}

pub(crate) fn key_number(ticket: &Ticket) -> u64 {
    ticket
        .key
        .rsplit_once('-')
        .and_then(|(_, number)| number.parse().ok())
        .unwrap_or(u64::MAX)
}

/// The live tickets the ticket cites by key and the live tickets that cite
/// it, each by ticket number; `None` when the ticket does not exist.
pub fn ticket_links<'a>(
    board: &'a Board,
    id_or_key: &str,
    prefix: &str,
) -> Option<(Vec<&'a Ticket>, Vec<&'a Ticket>)> {
    let ticket = find_ticket(board, id_or_key)?;
    let own_key = ticket.key.to_lowercase();
    let heads = key_heads(board, prefix);
    let cites = cited_keys(ticket, &heads);
    let (mut mentions, mut mentioned_by) = (Vec::new(), Vec::new());
    // ponytail: O(tickets x text x prefixes) per call; keep a key -> citing-tickets index updated on write if the board outgrows a scan.
    for other in board
        .tickets
        .values()
        .filter(|other| other.deleted_at.is_none() && other.id != ticket.id)
    {
        if cites.contains(&other.key.to_lowercase()) {
            mentions.push(other);
        }
        if cited_keys(other, &heads).contains(&own_key) {
            mentioned_by.push(other);
        }
    }
    mentions.sort_by_key(|ticket| key_number(ticket));
    mentioned_by.sort_by_key(|ticket| key_number(ticket));
    Some((mentions, mentioned_by))
}

/// Next free position at the bottom of a column, ignoring `except`.
pub(crate) fn next_order(board: &Board, status: &str, except: Option<&str>) -> u64 {
    board
        .tickets
        .values()
        .filter(|ticket| {
            ticket.status == status
                && ticket.deleted_at.is_none()
                && except.is_none_or(|id| ticket.id != id)
        })
        .map(|ticket| ticket.order)
        .max()
        .unwrap_or(0)
        + 1
}

pub(crate) fn next_key(board: &mut Board, prefix: &str) -> String {
    let mut number = board.next_number.max(1);
    let mut key = format!("{prefix}-{number}");
    while board.tickets.values().any(|ticket| ticket.key == key) {
        number += 1;
        key = format!("{prefix}-{number}");
    }
    board.next_number = number + 1;
    key
}

pub(crate) fn record(
    ticket: &mut Ticket,
    kind: &str,
    actor: &str,
    at: &str,
    changes: Vec<Change>,
    comment_id: Option<String>,
) {
    // The agent session (and turn) behind the call being handled, when an agent's turn made it.
    let caller = crate::session_links::caller();
    ticket.activity.push(Activity {
        id: new_id(),
        ticket_id: ticket.id.clone(),
        seq: ticket.activity.len() as u64 + 1,
        kind: kind.to_string(),
        actor: actor.to_string(),
        owner: owner_of(actor),
        at: at.to_string(),
        changes: if changes.is_empty() {
            None
        } else {
            Some(changes)
        },
        comment_id,
        session_id: caller.as_ref().map(|c| c.session_id.clone()),
        turn_id: caller.and_then(|c| c.turn_id),
        extra: Extra::new(),
    });
}

/// Keep the dates of a ticket's work after its status was set: `started_at` the
/// first time it is in a column of work or later, `done_at` while it is done.
fn stamp(ticket: &mut Ticket, stages: &Stages, at: &str) {
    let stage = stages.of(&ticket.status);
    if stage.is_started() && ticket.started_at.is_none() {
        ticket.started_at = Some(at.to_string());
    }
    if stage != Stage::Done {
        ticket.done_at = None;
    } else if ticket.done_at.is_none() {
        ticket.done_at = Some(at.to_string());
    }
}

/// Renumber a column 1..n in display order.
fn compact_column(board: &mut Board, status: &str) {
    let mut ids: Vec<(String, u64, String)> = board
        .tickets
        .values()
        .filter(|ticket| ticket.status == status && ticket.deleted_at.is_none())
        .map(|ticket| (ticket.id.clone(), ticket.order, ticket.created_at.clone()))
        .collect();
    ids.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.cmp(&b.2)));
    for (index, (id, _, _)) in ids.into_iter().enumerate() {
        if let Some(ticket) = board.tickets.get_mut(&id) {
            ticket.order = index as u64 + 1;
        }
    }
}

/// What a patch does to one relation of a ticket: outer `None` = nothing,
/// `Some(None)` = clear it, `Some(Some(id))` = set it.
type Relation = Option<Option<String>>;

/// The relation a patch asks for, as `Option<Option<&str>>` (absent / null /
/// a reference); a blank reference clears, like a blank assignee.
fn wanted_reference(wanted: Option<&Option<String>>) -> Option<Option<String>> {
    wanted.map(|reference| trimmed(reference.as_deref()))
}

/// Validate a new parent for `child` (`None` while the ticket is being
/// created) and return its id. One level only, and the parent must be live.
fn check_parent(board: &Board, child: Option<&str>, reference: &str) -> Result<String, String> {
    let id = resolve_id(board, reference).ok_or_else(|| format!("unknown parent: {reference}"))?;
    let parent = &board.tickets[&id];
    if let Some(child) = child
        && board.tickets[child].deleted_at.is_some()
    {
        return Err(format!(
            "{} is deleted; restore it before making it a subtask",
            board.tickets[child].key
        ));
    }
    if child == Some(id.as_str()) {
        return Err(format!("{} cannot be its own parent", parent.key));
    }
    if parent.deleted_at.is_some() {
        return Err(format!("parent {} is deleted", parent.key));
    }
    if parent.parent_id.is_some() {
        return Err(format!(
            "{} is itself a subtask; subtasks are one level deep",
            parent.key
        ));
    }
    if let Some(child) = child
        && !live_children(board, child).is_empty()
    {
        return Err(format!(
            "{} has subtasks and cannot become one; subtasks are one level deep",
            board.tickets[child].key
        ));
    }
    Ok(id)
}

fn parent_relation(
    board: &Board,
    child: &str,
    wanted: Option<&Option<String>>,
) -> Result<Relation, String> {
    let current = board.tickets[child].parent_id.as_deref();
    let Some(wanted) = wanted_reference(wanted) else {
        return Ok(None);
    };
    let Some(reference) = wanted else {
        return Ok(current.map(|_| None));
    };
    if resolve_id(board, &reference).as_deref() == current && current.is_some() {
        return Ok(None);
    }
    check_parent(board, Some(child), &reference).map(|id| Some(Some(id)))
}

fn project_relation(
    board: &Board,
    wanted: Option<&Option<String>>,
    current: Option<&str>,
) -> Result<Relation, String> {
    let Some(wanted) = wanted_reference(wanted) else {
        return Ok(None);
    };
    let Some(reference) = wanted else {
        return Ok(current.map(|_| None));
    };
    let project =
        find_project(board, &reference).ok_or_else(|| format!("unknown project: {reference}"))?;
    if current == Some(project.id.as_str()) {
        return Ok(None);
    }
    if project.archived_at.is_some() {
        return Err(format!(
            "project {} is archived; restore it before filing tickets under it",
            project.name
        ));
    }
    Ok(Some(Some(project.id.clone())))
}

fn release_relation(
    board: &Board,
    wanted: Option<&Option<String>>,
    current: Option<&str>,
) -> Result<Relation, String> {
    let Some(wanted) = wanted_reference(wanted) else {
        return Ok(None);
    };
    let Some(reference) = wanted else {
        return Ok(current.map(|_| None));
    };
    let release =
        find_release(board, &reference).ok_or_else(|| format!("unknown release: {reference}"))?;
    Ok((current != Some(release.id.as_str())).then(|| Some(release.id.clone())))
}

pub(crate) fn project_name(board: &Board, id: Option<&str>) -> Value {
    json!(id.map(|id| {
        board
            .projects
            .get(id)
            .map_or(id, |project| project.name.as_str())
    }))
}

pub(crate) fn release_name(board: &Board, id: Option<&str>) -> Value {
    json!(id.map(|id| {
        board
            .releases
            .get(id)
            .map_or(id, |release| release.name.as_str())
    }))
}

fn ticket_key(board: &Board, id: Option<&str>) -> Value {
    json!(id.map(|id| {
        board
            .tickets
            .get(id)
            .map_or(id, |ticket| ticket.key.as_str())
    }))
}

/// Activity on the parent side of an attach or detach: the parent changes
/// (it is written), so its `updated_at` moves like any other write.
fn note_subtask(
    board: &mut Board,
    parent: &str,
    kind: &str,
    change: Change,
    actor: &str,
    at: &str,
) {
    if let Some(parent) = board.tickets.get_mut(parent) {
        parent.updated_at = at.to_string();
        record(parent, kind, actor, at, vec![change], None);
    }
}

pub(crate) fn change(field: &str, from: Value, to: Value) -> Change {
    Change {
        field: field.into(),
        from,
        to,
        extra: Extra::new(),
    }
}

fn subtask_change(from: Value, to: Value) -> Change {
    change("subtask", from, to)
}

/// Point `child` at `next` (or at nothing) and write the matching activity
/// on the old and new parent. Returns the child's own `parent` change and the
/// ids of the parents written.
fn reparent(
    board: &mut Board,
    child: &str,
    next: Option<String>,
    actor: &str,
    at: &str,
) -> (Change, Vec<String>) {
    let key = board.tickets[child].key.clone();
    let old = board.tickets[child].parent_id.clone();
    let change = change(
        "parent",
        ticket_key(board, old.as_deref()),
        ticket_key(board, next.as_deref()),
    );
    board
        .tickets
        .get_mut(child)
        .expect("resolved id exists")
        .parent_id = next.clone();
    let mut written = Vec::new();
    if let Some(old) = old {
        let removed = subtask_change(json!(key), Value::Null);
        note_subtask(board, &old, "subtask.removed", removed, actor, at);
        written.push(old);
    }
    if let Some(next) = next {
        let added = subtask_change(Value::Null, json!(key));
        note_subtask(board, &next, "subtask.added", added, actor, at);
        written.push(next);
    }
    (change, written)
}

#[derive(Debug, Clone, Default)]
pub struct CreateTicketInput {
    pub title: String,
    pub description: Option<String>,
    pub status: Option<String>,
    pub priority: Option<String>,
    pub assignee: Option<String>,
    pub labels: Option<Vec<String>>,
    pub pills: Option<Vec<Pill>>,
    /// Parent ticket (uuid or key).
    pub parent: Option<String>,
    /// Project (id or name).
    pub project: Option<String>,
    /// Release (id or name).
    pub release: Option<String>,
    /// Milestones (id or name) of the ticket's project; one gives a ticket
    /// without a project its own.
    pub milestones: Option<Vec<String>>,
    /// `YYYY-MM-DD`.
    pub due_at: Option<String>,
    pub criteria: Option<Vec<CriterionInput>>,
    /// Tickets (uuid or key) it comes after.
    pub after: Option<Vec<String>>,
    pub actor: Option<String>,
    /// The origin of the call that creates the ticket (`iii.started_from`).
    pub started_from: Option<String>,
}

pub fn create_ticket(
    board: &mut Board,
    input: &CreateTicketInput,
    context: &BoardContext,
    at: &str,
) -> Result<Ticket, String> {
    let title = trimmed(Some(&input.title)).ok_or("title is required")?;
    let requested = trimmed(input.status.as_deref());
    if let Some(status) = &requested
        && !context.has_column(status)
    {
        return Err(format!("unknown status: {status}"));
    }
    let status = requested.unwrap_or_else(|| context.default_status.clone());
    let actor = actor_or_user(input.actor.as_deref());
    // Every relation is checked before the board is touched.
    let wrap = |value: &Option<String>| value.clone().map(Some);
    let parent = match wanted_reference(wrap(&input.parent).as_ref()).flatten() {
        Some(reference) => Some(check_parent(board, None, &reference)?),
        None => None,
    };
    let project = project_relation(board, wrap(&input.project).as_ref(), None)?.flatten();
    let release = release_relation(board, wrap(&input.release).as_ref(), None)?.flatten();
    let filed = milestones::file(
        board,
        &format!("\"{title}\""),
        project,
        &[],
        &milestones::Filing {
            set: input.milestones.as_deref(),
            ..Default::default()
        },
    )?;
    let due_at = match &input.due_at {
        Some(day) => clean_day("due_at", day)?,
        None => None,
    };
    let criteria = criteria::set(&[], input.criteria.as_deref().unwrap_or_default())?;
    let asked = after::Asked {
        set: input.after.as_deref(),
        ..after::Asked::default()
    };
    let after_ids = after::set(board, "the new ticket", None, &[], &asked)?;
    let priority = trimmed(input.priority.as_deref())
        .or_else(|| context.priorities.first().cloned())
        .unwrap_or_else(|| "medium".to_string());
    let key = next_key(board, &context.prefix);
    let assignee = trimmed(input.assignee.as_deref());
    let mut ticket = Ticket {
        id: new_id(),
        key,
        former_keys: Vec::new(),
        title,
        description: input.description.clone().unwrap_or_default(),
        status: status.clone(),
        priority,
        assignee_owner: assignee.as_deref().and_then(owner_of),
        assignee,
        claim: None,
        labels: input
            .labels
            .as_deref()
            .map(clean_labels)
            .unwrap_or_default(),
        pills: input.pills.as_deref().map(clean_pills).unwrap_or_default(),
        parent_id: parent.clone(),
        project_id: filed.project_id.clone(),
        release_id: release.clone(),
        milestone_ids: filed.milestone_ids.clone(),
        due_at,
        criteria,
        after_ids,
        order: next_order(board, &status, None),
        created_at: at.to_string(),
        updated_at: at.to_string(),
        created_by: actor.clone(),
        started_from: input.started_from.clone(),
        ..Ticket::default()
    };
    stamp(&mut ticket, &context.stages(), at);
    let mut created = vec![change("status", Value::Null, json!(status))];
    for (field, to) in [
        ("assignee", json!(ticket.assignee)),
        ("parent", ticket_key(board, parent.as_deref())),
        ("project", project_name(board, filed.project_id.as_deref())),
        ("release", release_name(board, release.as_deref())),
    ] {
        if !to.is_null() {
            created.push(change(field, Value::Null, to));
        }
    }
    created.extend(filed.changes());
    if !ticket.after_ids.is_empty() {
        let told = after::told(board, &[], &ticket.after_ids);
        created.push(change("after", Value::Null, told.to));
    }
    record(&mut ticket, "ticket.created", &actor, at, created, None);
    if let Some(parent) = &parent {
        let added = subtask_change(Value::Null, json!(ticket.key));
        note_subtask(board, parent, "subtask.added", added, &actor, at);
    }
    board.tickets.insert(ticket.id.clone(), ticket.clone());
    Ok(ticket)
}

/// Fields `kanban::ticket::update` accepts. `None` = leave alone;
/// `assignee: Some(None)` = unassign. `labels` replaces the set; then
/// `remove_labels` and `add_labels` edit it (in that order) on the labels the
/// ticket has when the write runs, so concurrent label edits do not overwrite
/// each other.
#[derive(Debug, Clone, Default)]
pub struct UpdatePatch {
    pub title: Option<String>,
    pub description: Option<String>,
    pub priority: Option<String>,
    pub assignee: Option<Option<String>>,
    pub status: Option<String>,
    pub labels: Option<Vec<String>>,
    pub add_labels: Option<Vec<String>>,
    pub remove_labels: Option<Vec<String>>,
    /// Replaces the whole pill set.
    pub pills: Option<Vec<Pill>>,
    /// Parent ticket (uuid or key); `Some(None)` detaches.
    pub parent: Option<Option<String>>,
    /// Project (id or name); `Some(None)` clears.
    pub project: Option<Option<String>>,
    /// Release (id or name); `Some(None)` clears.
    pub release: Option<Option<String>>,
    /// Milestones (id or name): the whole set. Then `remove_milestones` and
    /// `add_milestones` edit it, in that order, as the labels are.
    pub milestones: Option<Vec<String>>,
    pub add_milestones: Option<Vec<String>>,
    pub remove_milestones: Option<Vec<String>>,
    /// Put the live subtasks in the same milestones.
    pub add_subtasks: bool,
    /// `YYYY-MM-DD`; `Some(None)` clears.
    pub due_at: Option<Option<String>>,
    /// The whole list; an entry already there keeps whether it is met.
    pub criteria: Option<Vec<CriterionInput>>,
    /// Tickets (uuid or key) it comes after: the whole list. Then `remove_after`
    /// and `add_after` edit it, in that order, as the labels are.
    pub after: Option<Vec<String>>,
    pub add_after: Option<Vec<String>>,
    pub remove_after: Option<Vec<String>>,
}

#[derive(Debug)]
pub struct UpdateResult {
    pub ticket: Ticket,
    pub changes: Vec<Change>,
    /// Ids of the other tickets this write changed: the old and the new
    /// parent of an attach or detach, the subtasks put in a milestone.
    pub related: Vec<String>,
    /// The milestones the ticket left because it changed project.
    pub left_milestones: Vec<MilestoneRef>,
}

pub fn update_ticket(
    board: &mut Board,
    id_or_key: &str,
    patch: &UpdatePatch,
    actor: &str,
    context: &BoardContext,
    at: &str,
) -> Result<Option<UpdateResult>, String> {
    let Some(id) = resolve_id(board, id_or_key) else {
        return Ok(None);
    };
    // Relations are checked before the board is touched.
    let current = &board.tickets[&id];
    let parent = parent_relation(board, &id, patch.parent.as_ref())?;
    let project = project_relation(board, patch.project.as_ref(), current.project_id.as_deref())?;
    let release = release_relation(board, patch.release.as_ref(), current.release_id.as_deref())?;
    let filing = milestones::Filing {
        set: patch.milestones.as_deref(),
        add: patch.add_milestones.as_deref().unwrap_or_default(),
        remove: patch.remove_milestones.as_deref().unwrap_or_default(),
    };
    let next_project = match &project {
        Some(next) => next.clone(),
        None => current.project_id.clone(),
    };
    let filed = milestones::file(
        board,
        &current.key,
        next_project,
        &current.milestone_ids,
        &filing,
    )?;
    let subtasks = if patch.add_subtasks {
        milestones::file_subtasks(board, &id, &filed, &filing)?
    } else {
        Vec::new()
    };
    let due_at = match &patch.due_at {
        Some(Some(day)) => Some(clean_day("due_at", day)?),
        Some(None) => Some(None),
        None => None,
    };
    let criteria = patch
        .criteria
        .as_deref()
        .map(|wanted| criteria::set(&current.criteria, wanted))
        .transpose()?;
    let asked = after::Asked {
        set: patch.after.as_deref(),
        remove: patch.remove_after.as_deref().unwrap_or_default(),
        add: patch.add_after.as_deref().unwrap_or_default(),
    };
    let after_ids = after::set(board, &current.key, Some(&id), &current.after_ids, &asked)?;
    let after = after::told(board, &current.after_ids, &after_ids);
    let mut changes: Vec<Change> = Vec::new();
    let mut related: Vec<String> = Vec::new();
    {
        let ticket = board.tickets.get_mut(&id).expect("resolved id exists");
        let mut apply = |field: &str, before: Value, next: Value| {
            if before == next {
                return;
            }
            changes.push(change(field, before, next));
        };
        if let Some(title) = &patch.title {
            let title = title.trim().to_string();
            if title.is_empty() {
                return Err("title cannot be empty".to_string());
            }
            apply("title", json!(ticket.title), json!(title));
            ticket.title = title;
        }
        if let Some(description) = &patch.description {
            let description = description.trim().to_string();
            apply("description", json!(ticket.description), json!(description));
            ticket.description = description;
        }
        if let Some(priority) = &patch.priority {
            let priority = priority.trim().to_string();
            apply("priority", json!(ticket.priority), json!(priority));
            ticket.priority = priority;
        }
        if let Some(assignee) = &patch.assignee {
            let assignee = assignee.as_deref().and_then(|value| trimmed(Some(value)));
            let owner = assignee.as_deref().and_then(owner_of);
            // Ana's tech-lead is not Bruno's: the same id can be another agent.
            if ticket.assignee == assignee && ticket.assignee_owner != owner {
                let who = |owner: &Option<String>| {
                    signed(assignee.as_deref().unwrap_or_default(), owner.as_deref())
                };
                apply(
                    "assignee",
                    json!(who(&ticket.assignee_owner)),
                    json!(who(&owner)),
                );
            } else {
                apply("assignee", json!(ticket.assignee), json!(assignee));
            }
            ticket.assignee_owner = owner;
            ticket.assignee = assignee;
        }
        if let Some(status) = &patch.status {
            let status = status.trim().to_string();
            if !context.has_column(&status) {
                return Err(format!("unknown status: {status}"));
            }
            if ticket.deleted_at.is_some() && ticket.status != status {
                return Err("cannot move a deleted ticket".to_string());
            }
            apply("status", json!(ticket.status), json!(status));
            ticket.status = status;
        }
        if let Some(due_at) = due_at {
            apply("due_at", json!(ticket.due_at), json!(due_at));
            ticket.due_at = due_at;
        }
        if let Some(criteria) = criteria {
            apply(
                "criteria",
                json!(criteria::texts(&ticket.criteria)),
                json!(criteria::texts(&criteria)),
            );
            for gone in criteria::dropped(&ticket.criteria, &criteria) {
                apply("criterion_dropped", json!(gone), Value::Null);
            }
            ticket.criteria = criteria;
        }
        apply(&after.field, after.from, after.to);
        ticket.after_ids = after_ids;
        if patch.labels.is_some() || patch.add_labels.is_some() || patch.remove_labels.is_some() {
            let mut labels = match &patch.labels {
                Some(labels) => clean_labels(labels),
                None => ticket.labels.clone(),
            };
            for gone in clean_labels(patch.remove_labels.as_deref().unwrap_or_default()) {
                labels.retain(|label| !label.eq_ignore_ascii_case(&gone));
            }
            for added in clean_labels(patch.add_labels.as_deref().unwrap_or_default()) {
                if !labels
                    .iter()
                    .any(|label| label.eq_ignore_ascii_case(&added))
                {
                    labels.push(added);
                }
            }
            apply("labels", json!(ticket.labels), json!(labels));
            ticket.labels = labels;
        }
        if let Some(pills) = &patch.pills {
            let pills = clean_pills(pills);
            apply("pills", json!(ticket.pills), json!(pills));
            ticket.pills = pills;
        }
    }
    if let Some(next) = parent {
        let (change, written) = reparent(board, &id, next, actor, at);
        changes.push(change);
        related = written;
    }
    changes.extend(milestones::apply(board, &id, &filed));
    for (child, filed) in subtasks {
        let written = milestones::apply(board, &child, &filed);
        if written.is_empty() {
            continue;
        }
        let ticket = board.tickets.get_mut(&child).expect("listed child exists");
        ticket.updated_at = at.to_string();
        record(ticket, "ticket.updated", actor, at, written, None);
        related.push(child);
    }
    if let Some(next) = release {
        let before = board.tickets[&id].release_id.clone();
        changes.push(change(
            "release",
            release_name(board, before.as_deref()),
            release_name(board, next.as_deref()),
        ));
        board
            .tickets
            .get_mut(&id)
            .expect("resolved id exists")
            .release_id = next;
    }
    if changes.is_empty() {
        let ticket = board.tickets[&id].clone();
        return Ok(Some(UpdateResult {
            ticket,
            changes,
            related,
            left_milestones: filed.left,
        }));
    }
    if changes.iter().any(|change| change.field == "status") {
        let status = board.tickets[&id].status.clone();
        let order = next_order(board, &status, Some(&id));
        board
            .tickets
            .get_mut(&id)
            .expect("resolved id exists")
            .order = order;
    }
    let ticket = board.tickets.get_mut(&id).expect("resolved id exists");
    stamp(ticket, &context.stages(), at);
    ticket.updated_at = at.to_string();
    end_claim(ticket, context);
    record(ticket, "ticket.updated", actor, at, changes.clone(), None);
    Ok(Some(UpdateResult {
        ticket: ticket.clone(),
        changes,
        related,
        left_milestones: filed.left,
    }))
}

/// Whether the agent `name` with this owner runs on the machine that is
/// calling: two people can both have a `tech-lead`.
fn own_agent(owner: Option<&str>, name: &str) -> bool {
    owner == owner_of(name).as_deref()
}

/// Drop a claim that is over: the ticket is closed, went back before the
/// column it was claimed in, or belongs to someone else now.
fn end_claim(ticket: &mut Ticket, context: &BoardContext) {
    let over = ticket.claim.as_ref().is_some_and(|claim| {
        context.is_closed(&ticket.status)
            || context.position(&ticket.status) < context.position(&claim.status)
            || ticket.assignee.as_deref() != Some(&claim.by)
            || ticket.assignee_owner != claim.owner
    });
    if over {
        ticket.claim = None;
    }
}

/// The code of a claim on a ticket somebody else is working on.
pub const ALREADY_CLAIMED: &str = "ALREADY_CLAIMED";
/// The code of a claim on a ticket that is done, canceled or deleted.
pub const TICKET_CLOSED: &str = "TICKET_CLOSED";
/// The code of an edit made on a text that changed meanwhile.
pub const EDIT_CONFLICT: &str = "EDIT_CONFLICT";
/// Where a claimed ticket goes when the claim names no column.
const WORKING_COLUMN: &str = "in_progress";

#[derive(Debug, Clone, Default)]
pub struct ClaimInput {
    pub actor: String,
    pub status: Option<String>,
    /// Claim it although somebody else has it.
    pub take_over: bool,
}

/// `tech-lead (ana)`, or `tech-lead` with no owner.
fn signed(name: &str, owner: Option<&str>) -> String {
    owner.map_or_else(|| name.to_string(), |owner| format!("{name} ({owner})"))
}

/// Take a ticket to work on it: the caller becomes its assignee and it moves
/// to the working column, in one write, so of two agents that ask at once one
/// is refused. The same caller (agent, owner and session) may claim again.
pub fn claim_ticket(
    board: &mut Board,
    id_or_key: &str,
    input: &ClaimInput,
    context: &BoardContext,
    at: &str,
) -> Result<Option<UpdateResult>, Refused> {
    let Some(ticket) = find_ticket(board, id_or_key) else {
        return Ok(None);
    };
    let key = ticket.key.clone();
    if ticket.deleted_at.is_some() || context.is_closed(&ticket.status) {
        let state = if ticket.deleted_at.is_some() {
            "deleted"
        } else {
            &ticket.status
        };
        return Err(Refused::coded(
            TICKET_CLOSED,
            format!("{key} is {state}; there is nothing to claim"),
        ));
    }
    let owner = owner_of(&input.actor);
    let session_id = crate::session_links::caller().map(|caller| caller.session_id);
    let before = ticket.claim.clone();
    let mine = |claim: &Claim| {
        claim.by == input.actor && claim.owner == owner && claim.session_id == session_id
    };
    if let Some(claim) = before.as_ref().filter(|claim| !mine(claim))
        && !input.take_over
    {
        let session = claim
            .session_id
            .as_deref()
            .map(|session| format!(", session {session}"))
            .unwrap_or_default();
        return Err(Refused::coded(
            ALREADY_CLAIMED,
            format!(
                "{} is working on {key} since {}{session}. Leave it to them, or pass take_over when you know that work has stopped",
                signed(&claim.by, claim.owner.as_deref()),
                claim.at,
            ),
        ));
    }
    let status = trimmed(input.status.as_deref()).or_else(|| {
        let working = context.position(WORKING_COLUMN);
        (context.position(&ticket.status) < working).then(|| WORKING_COLUMN.to_string())
    });
    let patch = UpdatePatch {
        assignee: Some(Some(input.actor.clone())),
        status,
        ..UpdatePatch::default()
    };
    let id = ticket.id.clone();
    // Not the old claim's to end: a takeover replaces it below.
    let mut result = update_ticket(board, &id, &patch, &input.actor, context, at)?
        .expect("the ticket was found above");
    if before.as_ref().is_some_and(mine) && result.changes.is_empty() {
        return Ok(Some(result));
    }
    let ticket = board.tickets.get_mut(&id).expect("resolved id exists");
    // The same profile of another person: the assignee reads the same and is not.
    ticket.assignee_owner = owner.clone();
    ticket.claim = Some(Claim {
        by: input.actor.clone(),
        owner,
        session_id,
        status: ticket.status.clone(),
        at: at.to_string(),
    });
    ticket.updated_at = at.to_string();
    let who = |claim: &Claim| match &claim.owner {
        Some(owner) => json!({ "by": claim.by, "owner": owner }),
        None => json!({ "by": claim.by }),
    };
    let change = Change {
        field: "claim".into(),
        from: json!(before.as_ref().map(who)),
        to: json!(ticket.claim.as_ref().map(who)),
        ..Change::default()
    };
    match ticket
        .activity
        .last_mut()
        .filter(|_| !result.changes.is_empty())
    {
        // One write, one entry.
        Some(entry) => entry.changes.get_or_insert_default().push(change.clone()),
        None => record(
            ticket,
            "ticket.updated",
            &input.actor,
            at,
            vec![change.clone()],
            None,
        ),
    }
    result.changes.push(change);
    result.ticket = ticket.clone();
    Ok(Some(result))
}

/// Refuse a patch made on what the ticket was at `since` (the `updated_at` it
/// was read with) when one of the same fields was changed after it.
pub fn check_unchanged(ticket: &Ticket, patch: &UpdatePatch, since: &str) -> Result<(), Refused> {
    let since = chrono::DateTime::parse_from_rfc3339(since.trim())
        .map_err(|_| format!("if_unchanged_since is not a timestamp: {since}"))?;
    let written: Vec<&str> = [
        ("title", patch.title.is_some()),
        ("description", patch.description.is_some()),
        ("status", patch.status.is_some()),
        ("priority", patch.priority.is_some()),
        ("assignee", patch.assignee.is_some()),
        ("labels", patch.labels.is_some()),
        ("pills", patch.pills.is_some()),
        ("parent", patch.parent.is_some()),
        ("project", patch.project.is_some()),
        ("release", patch.release.is_some()),
        ("due_at", patch.due_at.is_some()),
        ("criteria", patch.criteria.is_some()),
        ("criterion", patch.criteria.is_some()),
        ("criterion_dropped", patch.criteria.is_some()),
        // The whole list: what adds or takes one away edits the one there is.
        ("milestone", patch.milestones.is_some()),
    ]
    .into_iter()
    .filter_map(|(field, given)| given.then_some(field))
    .collect();
    let newer = ticket
        .activity
        .iter()
        .rev()
        .take_while(|entry| {
            chrono::DateTime::parse_from_rfc3339(&entry.at).is_ok_and(|at| at > since)
        })
        .find_map(|entry| {
            let change = entry
                .changes
                .iter()
                .flatten()
                .find(|change| written.contains(&change.field.as_str()))?;
            Some((change.field.clone(), entry))
        });
    match newer {
        None => Ok(()),
        Some((field, entry)) => Err(Refused::coded(
            EDIT_CONFLICT,
            format!(
                "{} changed the {field} of {} at {}, after you read it. Read the ticket again, then write what should stay of both",
                signed(&entry.actor, entry.owner.as_deref()),
                ticket.key,
                entry.at,
            ),
        )),
    }
}

/// Move a ticket to a column at an optional zero-based position. Reordering
/// inside a lane records no activity; a lane change records `ticket.moved`.
/// Moving a ticket to where it already is changes nothing (no `updated_at`
/// bump), and a deleted ticket cannot be moved: restore it first.
pub fn move_ticket(
    board: &mut Board,
    id_or_key: &str,
    status: &str,
    index: Option<usize>,
    actor: Option<&str>,
    context: &BoardContext,
    at: &str,
) -> Result<Option<Ticket>, String> {
    let status = status.trim();
    if status.is_empty() || !context.has_column(status) {
        return Err(format!("unknown status: {status}"));
    }
    let Some(id) = resolve_id(board, id_or_key) else {
        return Ok(None);
    };
    if board.tickets[&id].deleted_at.is_some() {
        return Err("cannot move a deleted ticket".to_string());
    }
    let actor = actor_or_user(actor);
    let previous = board.tickets[&id].status.clone();

    let mut column: Vec<&Ticket> = board
        .tickets
        .values()
        .filter(|row| row.status == status && row.deleted_at.is_none())
        .collect();
    column.sort_by(|a, b| by_order(a, b));
    let mut ordered: Vec<String> = column
        .iter()
        .filter(|row| row.id != id)
        .map(|row| row.id.clone())
        .collect();
    let position = index.unwrap_or(ordered.len()).min(ordered.len());
    ordered.insert(position, id.clone());
    if previous == status && column.iter().map(|row| &row.id).eq(&ordered) {
        return Ok(Some(board.tickets[&id].clone()));
    }
    for (offset, row_id) in ordered.into_iter().enumerate() {
        if let Some(row) = board.tickets.get_mut(&row_id) {
            row.order = offset as u64 + 1;
        }
    }
    {
        let ticket = board.tickets.get_mut(&id).expect("resolved id exists");
        ticket.status = status.to_string();
        ticket.updated_at = at.to_string();
        end_claim(ticket, context);
        stamp(ticket, &context.stages(), at);
    }
    if previous != status {
        compact_column(board, &previous);
        let ticket = board.tickets.get_mut(&id).expect("resolved id exists");
        record(
            ticket,
            "ticket.moved",
            &actor,
            at,
            vec![change("status", json!(previous), json!(status))],
            None,
        );
    }
    Ok(Some(board.tickets[&id].clone()))
}

pub fn delete_ticket(board: &mut Board, id_or_key: &str, actor: &str, at: &str) -> Option<Ticket> {
    let ticket = find_ticket_mut(board, id_or_key)?;
    if ticket.deleted_at.is_none() {
        ticket.deleted_at = Some(at.to_string());
        ticket.updated_at = at.to_string();
        ticket.claim = None;
        record(ticket, "ticket.deleted", actor, at, Vec::new(), None);
    }
    Some(ticket.clone())
}

/// Bring a deleted ticket back. A subtask whose parent can no longer hold it
/// (deleted, gone, or a subtask itself by now) comes back detached, with the
/// activity and the written parent of a normal detach: `changes` carries the
/// `parent` change and `related` the old parent. So does one that comes after a
/// ticket which was put after it meanwhile: it no longer comes after that one.
pub fn restore_ticket(
    board: &mut Board,
    id_or_key: &str,
    actor: &str,
    at: &str,
) -> Option<UpdateResult> {
    let id = resolve_id(board, id_or_key)?;
    let mut result = UpdateResult {
        ticket: board.tickets[&id].clone(),
        changes: Vec::new(),
        related: Vec::new(),
        left_milestones: Vec::new(),
    };
    if result.ticket.deleted_at.is_none() {
        return Some(result);
    }
    let orphaned = result.ticket.parent_id.as_deref().is_some_and(|parent| {
        board
            .tickets
            .get(parent)
            .is_none_or(|parent| parent.deleted_at.is_some() || parent.parent_id.is_some())
    });
    if orphaned {
        let (change, written) = reparent(board, &id, None, actor, at);
        let ticket = board.tickets.get_mut(&id).expect("resolved id exists");
        record(
            ticket,
            "ticket.updated",
            actor,
            at,
            vec![change.clone()],
            None,
        );
        result.changes.push(change);
        result.related = written;
    }
    let after_ids = after::restored(board, &board.tickets[&id]);
    if after_ids != board.tickets[&id].after_ids {
        let change = after::told(board, &board.tickets[&id].after_ids, &after_ids);
        let ticket = board.tickets.get_mut(&id).expect("resolved id exists");
        ticket.after_ids = after_ids;
        let told = vec![change.clone()];
        record(ticket, "ticket.updated", actor, at, told, None);
        result.changes.push(change);
    }
    let status = board.tickets[&id].status.clone();
    let order = next_order(board, &status, Some(&id));
    let ticket = board.tickets.get_mut(&id).expect("resolved id exists");
    ticket.deleted_at = None;
    ticket.updated_at = at.to_string();
    ticket.order = order;
    // Last, so the newest entry names the event: `ticket.restored`.
    record(ticket, "ticket.restored", actor, at, Vec::new(), None);
    result.ticket = ticket.clone();
    Some(result)
}

#[derive(Debug, Clone, Default)]
pub struct CreateCommentInput {
    pub ticket_id: String,
    pub body: String,
    pub parent_id: Option<String>,
    pub author: Option<String>,
}

#[derive(Debug)]
pub struct CommentResult {
    pub comment: Comment,
    pub ticket: Ticket,
}

pub fn create_comment(
    board: &mut Board,
    input: &CreateCommentInput,
    at: &str,
) -> Result<Option<CommentResult>, String> {
    let Some(ticket) = find_ticket_mut(board, &input.ticket_id) else {
        return Ok(None);
    };
    if ticket.deleted_at.is_some() {
        return Err("cannot comment on a deleted ticket".to_string());
    }
    let body = trimmed(Some(&input.body)).ok_or("comment body is required")?;
    let parent_id = match trimmed(input.parent_id.as_deref()) {
        None => None,
        Some(wanted) => {
            let parent = ticket
                .comments
                .iter()
                .find(|comment| comment.id == wanted)
                .ok_or_else(|| format!("unknown comment: {wanted}"))?;
            Some(
                parent
                    .parent_id
                    .clone()
                    .unwrap_or_else(|| parent.id.clone()),
            )
        }
    };
    let author = actor_or_user(input.author.as_deref());
    let comment = Comment {
        id: new_id(),
        ticket_id: ticket.id.clone(),
        parent_id,
        body,
        owner: owner_of(&author),
        author,
        created_at: at.to_string(),
        ..Comment::default()
    };
    Ok(Some(append_comment(ticket, comment, at)))
}

pub(crate) fn append_comment(ticket: &mut Ticket, comment: Comment, at: &str) -> CommentResult {
    ticket.comments.push(comment.clone());
    ticket.updated_at = at.to_string();
    record(
        ticket,
        "comment.created",
        &comment.author,
        at,
        Vec::new(),
        Some(comment.id.clone()),
    );
    CommentResult {
        comment,
        ticket: ticket.clone(),
    }
}

#[derive(Debug, Clone, Default)]
pub struct CommentFilter {
    pub ticket_id: String,
    pub author: Option<String>,
    pub exclude_author: Option<String>,
    pub parent_id: Option<String>,
    pub root_only: bool,
    pub since: Option<String>,
    pub include_deleted: bool,
    pub limit: Option<usize>,
}

pub fn list_comments(board: &Board, filter: &CommentFilter) -> Vec<Comment> {
    let Some(ticket) = find_ticket(board, &filter.ticket_id) else {
        return Vec::new();
    };
    if ticket.deleted_at.is_some() && !filter.include_deleted {
        return Vec::new();
    }
    let author = trimmed(filter.author.as_deref());
    let exclude = trimmed(filter.exclude_author.as_deref());
    let parent = trimmed(filter.parent_id.as_deref());
    let since = trimmed(filter.since.as_deref());
    let mut rows: Vec<Comment> = ticket
        .comments
        .iter()
        .filter(|comment| author.as_ref().is_none_or(|a| &comment.author == a))
        .filter(|comment| {
            exclude
                .as_ref()
                .is_none_or(|a| &comment.author != a || !own_agent(comment.owner.as_deref(), a))
        })
        .filter(|comment| {
            parent
                .as_ref()
                .is_none_or(|p| comment.parent_id.as_ref() == Some(p))
        })
        .filter(|comment| !filter.root_only || comment.parent_id.is_none())
        .filter(|comment| since.as_ref().is_none_or(|s| &comment.created_at > s))
        .cloned()
        .collect();
    rows.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    if let Some(limit) = filter.limit.filter(|limit| *limit > 0) {
        rows.truncate(limit);
    }
    rows
}

#[derive(Debug, Clone, Default)]
pub struct ActivityFilter {
    pub ticket_id: Option<String>,
    pub types: Option<Vec<String>>,
    pub since: Option<String>,
    pub limit: Option<usize>,
}

pub fn list_activity(board: &Board, filter: &ActivityFilter) -> Vec<Activity> {
    let tickets: Vec<&Ticket> = match &filter.ticket_id {
        Some(id) => find_ticket(board, id).into_iter().collect(),
        None => board.tickets.values().collect(),
    };
    let types = filter.types.clone().unwrap_or_default();
    let since = trimmed(filter.since.as_deref());
    let mut rows: Vec<Activity> = tickets
        .into_iter()
        .flat_map(|ticket| &ticket.activity)
        .filter(|entry| types.is_empty() || types.contains(&entry.kind))
        .filter(|entry| since.as_ref().is_none_or(|s| &entry.at > s))
        .cloned()
        .collect();
    if filter.ticket_id.is_some() {
        rows.sort_by_key(|entry| entry.seq);
    } else {
        rows.sort_by(|a, b| {
            b.at.cmp(&a.at)
                .then_with(|| b.seq.cmp(&a.seq))
                .then_with(|| a.id.cmp(&b.id))
        });
    }
    if let Some(limit) = filter.limit.filter(|limit| *limit > 0) {
        rows.truncate(limit);
    }
    rows
}
