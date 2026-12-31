//! Chat mentions of tickets, projects and milestones: `@kanban(id="<uuid>")`,
//! `@kanban-project(id="<uuid>")` and `@kanban-milestone(id="<uuid>")`.
//!
//! Each is a provider of its own, as each has a function of its own for an
//! agent to read it whole. Its search function feeds the composer's menu
//! (`@kanban:`) and its get function turns one id into the pill, the preview
//! card and the agent's one-line summary. The get function carries the
//! provider descriptor in its metadata (see `mention-contract`).

use mention_contract::{
    MentionField, MentionItem, MentionOpen, MentionProvider, MentionSearchRequest, MentionView,
    color, tone,
};
use serde_json::json;

use crate::board::{self, BoardContext, changed_at, name_line, summary_of};
use crate::config::KanbanConfig;
use crate::milestones::{self, MilestoneState};
use crate::plan::{self, ProjectStatus};
use crate::store::{Board, Milestone, Project, Ticket};

pub const SEARCH_FN: &str = "kanban::mention::search";
pub const GET_FN: &str = "kanban::mention::get";
pub const MENTION_NAME: &str = "kanban";
/// The console page that shows one ticket (`kanban/ui`).
pub const TICKET_PAGE: &str = "kanban-ticket";
pub const ICON: &str = "ticket";

pub fn provider() -> MentionProvider {
    MentionProvider::new(MENTION_NAME, "Tickets", SEARCH_FN)
        .description("A kanban ticket, by uuid or human key (KAN-12)")
        .icon(ICON)
        .color(color::BLUE)
        .details("kanban::ticket::get", "id")
}

/// Search rows for the `@kanban:` menu.
pub fn search(
    board: &Board,
    config: &KanbanConfig,
    request: &MentionSearchRequest,
) -> Vec<MentionItem> {
    board::search_tickets(board, request.trimmed_query(), request.effective_limit())
        .into_iter()
        .map(|ticket| item(ticket, config))
        .collect()
}

/// The parent ticket's key, the project's name and the release's name, for
/// the relations the ticket has and the board still knows.
fn relations(board: &Board, ticket: &Ticket) -> [(&'static str, Option<String>); 3] {
    [
        (
            "Parent",
            ticket
                .parent_id
                .as_deref()
                .and_then(|id| board.tickets.get(id))
                .map(|parent| parent.key.clone()),
        ),
        (
            "Project",
            ticket
                .project_id
                .as_deref()
                .and_then(|id| board.projects.get(id))
                .map(|project| project.name.clone()),
        ),
        (
            "Release",
            ticket
                .release_id
                .as_deref()
                .and_then(|id| board.releases.get(id))
                .map(|release| release.name.clone()),
        ),
    ]
}

/// The view of one ticket (live or soft-deleted).
pub fn view(board: &Board, ticket: &Ticket, config: &KanbanConfig) -> MentionView {
    let status = column_label(config, &ticket.status);
    let mut fields = vec![
        MentionField::new("Status", status.clone()),
        MentionField::new("Priority", ticket.priority.clone())
            .tone(priority_tone(&ticket.priority)),
    ];
    if let Some(assignee) = ticket.assignee.as_deref().filter(|a| !a.is_empty()) {
        fields.push(MentionField::new("Assignee", assignee));
    }
    for (label, value) in relations(board, ticket) {
        if let Some(value) = value {
            fields.push(MentionField::new(label, value));
        }
    }
    if !ticket.labels.is_empty() {
        fields.push(MentionField::new("Labels", ticket.labels.join(", ")));
    }
    if !ticket.comments.is_empty() {
        fields.push(MentionField::new(
            "Comments",
            ticket.comments.len().to_string(),
        ));
    }
    if ticket.deleted_at.is_some() {
        fields.push(MentionField::new("Deleted", "yes").tone(tone::DANGER));
    }
    MentionView {
        id: ticket.id.clone(),
        label: ticket.title.clone(),
        hint: Some(ticket.key.clone()),
        description: Some(status),
        icon: Some(ICON.to_string()),
        color: Some(ticket_color(ticket).to_string()),
        open: Some(MentionOpen::Page {
            page: TICKET_PAGE.to_string(),
            context: Some(json!({ "id": ticket.key })),
        }),
        summary: Some(summary(board, ticket, config)),
        data: Some(preview_data(board, ticket, config)),
        updated_at: Some(changed_at(ticket, board.plans.get(&ticket.id)).to_string()),
        fields,
    }
}

/// Longest description excerpt a mention carries.
const DESCRIPTION_EXCERPT_CHARS: usize = 280;

/// What the kanban preview card draws from: the board-card projection plus
/// the start of the description (never the comments or activity).
fn preview_data(board: &Board, ticket: &Ticket, config: &KanbanConfig) -> serde_json::Value {
    let mut data = serde_json::to_value(summary_of(board, ticket, &config.stages()))
        .unwrap_or_else(|_| json!({}));
    let description = ticket.description.trim();
    let excerpt: String = description
        .chars()
        .take(DESCRIPTION_EXCERPT_CHARS)
        .collect();
    let truncated = excerpt.len() < description.len();
    if let Some(object) = data.as_object_mut() {
        object.insert(
            "description".into(),
            json!(if truncated {
                format!("{}…", excerpt.trim_end())
            } else {
                excerpt
            }),
        );
    }
    data
}

fn item(ticket: &Ticket, config: &KanbanConfig) -> MentionItem {
    let mut description = format!(
        "{} · {}",
        column_label(config, &ticket.status),
        ticket.priority
    );
    if let Some(assignee) = ticket.assignee.as_deref().filter(|a| !a.is_empty()) {
        description.push_str(" · ");
        description.push_str(assignee);
    }
    MentionItem {
        id: ticket.id.clone(),
        label: ticket.title.clone(),
        hint: Some(ticket.key.clone()),
        description: Some(description),
        icon: None,
        color: Some(ticket_color(ticket).to_string()),
    }
}

/// A name as the agent's line has it: in quotes, on one line, so nothing in it reads as another part of the line.
fn quoted(name: &str) -> String {
    serde_json::to_string(&name_line(name)).unwrap_or_default()
}

fn summary(board: &Board, ticket: &Ticket, config: &KanbanConfig) -> String {
    let title = quoted(&ticket.title);
    let mut line = format!(
        "Kanban ticket {} {title} · status: {} · priority: {}",
        ticket.key,
        column_label(config, &ticket.status),
        ticket.priority,
    );
    match ticket.assignee.as_deref().filter(|a| !a.is_empty()) {
        Some(assignee) => line.push_str(&format!(" · assignee: {assignee}")),
        None => line.push_str(" · unassigned"),
    }
    for (label, value) in relations(board, ticket) {
        if let Some(value) = value {
            // A key is the worker's own; a project's or a release's name is somebody's words.
            let value = if label == "Parent" {
                value
            } else {
                quoted(&value)
            };
            line.push_str(&format!(" · {}: {value}", label.to_lowercase()));
        }
    }
    if !ticket.labels.is_empty() {
        line.push_str(&format!(" · labels: {}", ticket.labels.join(", ")));
    }
    if !ticket.comments.is_empty() {
        line.push_str(&format!(" · {} comment(s)", ticket.comments.len()));
    }
    if ticket.deleted_at.is_some() {
        line.push_str(" · deleted");
    }
    name_line(&line).into_owned()
}

fn column_label(config: &KanbanConfig, status: &str) -> String {
    config
        .columns
        .iter()
        .find(|column| column.id == status)
        .map(|column| column.label.clone())
        .unwrap_or_else(|| status.to_string())
}

fn ticket_color(ticket: &Ticket) -> &'static str {
    if ticket.deleted_at.is_some() {
        return color::NEUTRAL;
    }
    match ticket.priority.as_str() {
        "urgent" => color::ROSE,
        "high" => color::AMBER,
        "medium" => color::BLUE,
        "low" => color::NEUTRAL,
        _ => color::BLUE,
    }
}

fn priority_tone(priority: &str) -> &'static str {
    match priority {
        "urgent" => tone::DANGER,
        "high" => tone::WARNING,
        _ => tone::NEUTRAL,
    }
}

/* ── projects and milestones ──────────────────────────────────────────── */

pub const PROJECT_SEARCH_FN: &str = "kanban::mention::project::search";
pub const PROJECT_GET_FN: &str = "kanban::mention::project::get";
pub const PROJECT_MENTION: &str = "kanban-project";
pub const MILESTONE_SEARCH_FN: &str = "kanban::mention::milestone::search";
pub const MILESTONE_GET_FN: &str = "kanban::mention::milestone::get";
pub const MILESTONE_MENTION: &str = "kanban-milestone";
/// The console page that shows one project (`kanban/ui`).
const PROJECT_PAGE: &str = "kanban-projects";
const PROJECT_ICON: &str = "folder";
const MILESTONE_ICON: &str = "calendar";

pub fn project_provider() -> MentionProvider {
    MentionProvider::new(PROJECT_MENTION, "Projects", PROJECT_SEARCH_FN)
        .description("A kanban project, by uuid or name")
        .icon(PROJECT_ICON)
        .color(color::BLUE)
        .details("kanban::overview::get", "project")
}

pub fn milestone_provider() -> MentionProvider {
    MentionProvider::new(MILESTONE_MENTION, "Milestones", MILESTONE_SEARCH_FN)
        .description("A milestone of a kanban project, by uuid")
        .icon(MILESTONE_ICON)
        .color(color::BLUE)
        .details("kanban::milestone::get", "milestone")
}

/// How well something with this name answers a query: its name first, then any
/// of the texts beside it. `None` = it does not.
fn tier(name: &str, beside: &[&str], query: &str) -> Option<u8> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Some(0);
    }
    board::name_tier(name, &query).or_else(|| {
        beside
            .iter()
            .any(|text| text.to_lowercase().contains(&query))
            .then_some(u8::MAX)
    })
}

/// A project's own color; the palettes have the same names.
fn project_color(project: Option<&Project>) -> &str {
    project
        .and_then(|project| project.color.as_deref())
        .unwrap_or(color::BLUE)
}

fn project_line(board: &Board, project: &Project, context: &BoardContext) -> String {
    let view = plan::project_view(board, project, context);
    match view.status {
        ProjectStatus::Active => format!("{} of {} done", view.done, view.total),
        ProjectStatus::Archived => format!("archived · {} of {} done", view.done, view.total),
    }
}

/// Search rows for the `@kanban-project:` menu: the ones not archived, the one
/// written last first.
pub fn search_projects(
    board: &Board,
    context: &BoardContext,
    request: &MentionSearchRequest,
) -> Vec<MentionItem> {
    let mut hits: Vec<(u8, &Project)> = board
        .projects
        .values()
        .filter(|project| project.archived_at.is_none())
        .filter_map(|project| {
            tier(&project.name, &[&project.description], &request.query).map(|tier| (tier, project))
        })
        .collect();
    hits.sort_by(|(a_tier, a), (b_tier, b)| {
        a_tier
            .cmp(b_tier)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.name.cmp(&b.name))
    });
    hits.into_iter()
        .take(request.effective_limit())
        .map(|(_, project)| MentionItem {
            id: project.id.clone(),
            label: project.name.clone(),
            hint: None,
            description: Some(project_line(board, project, context)),
            icon: None,
            color: Some(project_color(Some(project)).to_string()),
        })
        .collect()
}

fn open_project(id: &str) -> Option<MentionOpen> {
    Some(MentionOpen::Page {
        page: PROJECT_PAGE.to_string(),
        context: Some(json!({ "id": id })),
    })
}

fn questions_field(open: u64) -> Option<MentionField> {
    (open > 0).then(|| MentionField::new("Open questions", open.to_string()).tone(tone::WARNING))
}

/// `label: value` for each field, as the agent's line has them. `named` is the label of the field that has another
/// name in it, with what the line says there.
fn line(what: &str, name: &str, fields: &[MentionField], named: (&str, String)) -> String {
    let name = quoted(name);
    let line = fields
        .iter()
        .fold(format!("Kanban {what} {name}"), |line, field| {
            let value = if field.label == named.0 {
                &named.1
            } else {
                &field.value
            };
            format!("{line} · {}: {value}", field.label.to_lowercase())
        });
    name_line(&line).into_owned()
}

/// The view of one project, by id or name, archived or not.
pub fn project_view(board: &Board, context: &BoardContext, reference: &str) -> Option<MentionView> {
    let project = board::find_project(board, reference)?;
    let view = plan::project_view(board, project, context);
    let steps = milestones::of_project(board, &project.id);
    let mut fields = vec![
        MentionField::new(
            "Status",
            match view.status {
                ProjectStatus::Active => "active",
                ProjectStatus::Archived => "archived",
            },
        ),
        MentionField::new("Done", format!("{} of {}", view.done, view.total)),
    ];
    let next = steps.iter().find(|step| step.completed_at.is_none());
    if let Some(next) = next {
        fields.push(MentionField::new(NEXT, with_day(next, next.name.clone())));
    }
    let named = next.map(|next| with_day(next, quoted(&next.name)));
    fields.extend(questions_field(view.open_questions));
    Some(MentionView {
        id: project.id.clone(),
        label: project.name.clone(),
        hint: None,
        description: Some(project_line(board, project, context)),
        icon: Some(PROJECT_ICON.to_string()),
        color: Some(project_color(Some(project)).to_string()),
        open: open_project(&project.id),
        summary: Some(line(
            "project",
            &project.name,
            &fields,
            (NEXT, named.unwrap_or_default()),
        )),
        data: None,
        updated_at: Some(project.updated_at.clone()),
        fields,
    })
}

const NEXT: &str = "Next milestone";

fn with_day(milestone: &Milestone, name: String) -> String {
    match &milestone.target_at {
        Some(day) => format!("{name}, due {day}"),
        None => name,
    }
}

/// Search rows for the `@kanban-milestone:` menu, by its name or its project's:
/// the open ones by the day they are due, then the completed ones.
pub fn search_milestones(board: &Board, request: &MentionSearchRequest) -> Vec<MentionItem> {
    let mut hits: Vec<(u8, &Milestone, &Project)> = milestones::list(board, None, true)
        .into_iter()
        .filter_map(|step| {
            let project = board.projects.get(&step.project_id)?;
            let beside = [project.name.as_str(), step.description.as_str()];
            tier(&step.name, &beside, &request.query).map(|tier| (tier, step, project))
        })
        .collect();
    // No day is the last of the days; the sort keeps the project's own order.
    let day = |step: &Milestone| step.target_at.clone().unwrap_or_else(|| "~".into());
    hits.sort_by(|(a_tier, a, _), (b_tier, b, _)| {
        a_tier
            .cmp(b_tier)
            .then_with(|| a.completed_at.is_some().cmp(&b.completed_at.is_some()))
            .then_with(|| day(a).cmp(&day(b)))
    });
    hits.into_iter()
        .take(request.effective_limit())
        .map(|(_, step, project)| MentionItem {
            id: step.id.clone(),
            label: step.name.clone(),
            hint: Some(project.name.clone()),
            description: Some(match (&step.completed_at, &step.target_at) {
                (Some(_), _) => "completed".to_string(),
                (None, Some(day)) => format!("due {day}"),
                (None, None) => "no date".to_string(),
            }),
            icon: None,
            color: Some(project_color(Some(project)).to_string()),
        })
        .collect()
}

/// The view of one milestone, by id, or by a name only one has. A deleted one
/// still resolves, and says so.
pub fn milestone_view(
    board: &Board,
    context: &BoardContext,
    reference: &str,
) -> Option<MentionView> {
    let step = board
        .milestones
        .get(reference.trim())
        .or_else(|| milestones::resolve(board, reference, None).ok())?;
    let project = board.projects.get(&step.project_id);
    let view = milestones::view_of(board, &step.id, context);
    let state = match view.state {
        MilestoneState::Planned => "planned",
        MilestoneState::Active => "active",
        MilestoneState::Ready => "ready to complete",
        MilestoneState::Completed => "completed",
    };
    let mut fields = Vec::new();
    if let Some(project) = project {
        fields.push(MentionField::new("Project", project.name.clone()));
    }
    fields.push(MentionField::new("State", state));
    fields.push(MentionField::new(
        "Done",
        format!("{} of {}", view.counts.done, view.counts.total),
    ));
    if let Some(day) = &step.target_at {
        fields.push(MentionField::new("Due", day.clone()));
    }
    fields.extend(questions_field(view.open_questions));
    if step.deleted_at.is_some() {
        fields.push(MentionField::new("Deleted", "yes").tone(tone::DANGER));
    }
    Some(MentionView {
        id: step.id.clone(),
        label: step.name.clone(),
        hint: project.map(|project| project.name.clone()),
        description: Some(state.to_string()),
        icon: Some(MILESTONE_ICON.to_string()),
        color: Some(match step.deleted_at {
            Some(_) => color::NEUTRAL.to_string(),
            None => project_color(project).to_string(),
        }),
        open: open_project(&step.project_id),
        summary: Some(line(
            "milestone",
            &step.name,
            &fields,
            (
                "Project",
                project
                    .map(|project| quoted(&project.name))
                    .unwrap_or_default(),
            ),
        )),
        data: None,
        updated_at: Some(step.updated_at.clone()),
        fields,
    })
}
