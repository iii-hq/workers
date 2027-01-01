//! The event functions this worker hosts.
//!
//! - `kanban::on-change` is called after every mutation with the whole ticket
//!   (a `TicketView`: parent, live children and progress included). Args
//!   `{ ticket_id?, parent_id?, release_id?, project_id?, ticket?, events?, board? }`:
//!   `ticket_id` matches the uuid or the human key; `parent_id` (uuid or key)
//!   selects that ticket and each of its subtasks; `release_id` and
//!   `project_id` (id or name) select a ticket in that release or project and
//!   one a write just took out of it; `events` narrows by event name. An
//!   unknown reference matches nothing. A write that touches two tickets
//!   (attach, detach) calls it once per ticket.
//!   `ticket.progress` (a plan or a criterion) carries the ticket's summary
//!   only, whatever the observer asked for.
//!   Three events name no ticket, so no observer with a ticket or parent arg
//!   gets them: `config.updated` (`{ event, at }`) follows a reload of the
//!   configuration (columns, statuses, priorities); `plan.updated`
//!   (`{ event, kind, id, project_id?, at }`) a write to a project, a release
//!   or a milestone; `working.updated` (`{ event, project_ids, at }`) a change
//!   of who works on which ticket.
//!   A change on the team board ([`crate::remote`]) is called here too, with
//!   `board: "team"`; the `board` arg narrows to one of the two.
//! - `kanban::on-comment` is called once per comment created. Args
//!   `{ ticket_id?, parent_id?, author?, exclude_author?, root_only?, ticket? }`:
//!   a comment on that ticket (`ticket_id`) or on that ticket or any of its
//!   subtasks (`parent_id`); an observer with neither is rejected
//!   ([`TICKET_OR_PARENT_REQUIRED`]).
//! - `kanban::on-notice` ([`crate::inbox`]) is called for each change that
//!   asks for the attention of the person of this machine.
//!
//! All are private (only this worker calls them) and their handler returns
//! the event. Their match hooks choose the observers whose args select the
//! event; their deliver hooks call each chosen observer whose filters match
//! the call through itself (`Void`), with the event, or with its summary-sized
//! form when its args say `ticket: summary`. The observer's metadata reaches
//! its target as the sidecar; this worker never sees it.

use iii_sdk::errors::Error;
use iii_sdk::{
    Call, CallAction, CallRequest, CallRequestWithMetadata, IIIClient, Match, ObserveRejection,
    Observer, RegisterFunction,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::board::{EntityRef, TicketSummary, TicketView, same_name, summarize};
use crate::functions::Ctx;
pub use crate::inbox::ON_NOTICE_FN;
use crate::inbox::{self, Notice, NoticeKind};
use crate::members::ME;
use crate::store::{Activity, Board, Comment};

pub const ON_CHANGE_FN: &str = "kanban::on-change";
pub const ON_COMMENT_FN: &str = "kanban::on-comment";

/// `kanban::on-comment` rejects an observer that names neither a ticket nor a
/// parent.
pub const TICKET_OR_PARENT_REQUIRED: &str = "TICKET_OR_PARENT_REQUIRED";

/// The call metadata key that carries a change's releases to the match hook.
/// They select observers by `release_id` and are not part of the event.
const RELEASES_KEY: &str = "releases";
/// The same for `project_id`.
const PROJECTS_KEY: &str = "projects";
/// The key of the ticket's parent, which a summary does not carry.
const PARENT_KEY: &str = "parent_key";
/// Where a change on its way to a machine of the team has the metadata of the
/// call there.
const METADATA_KEY: &str = "metadata";

/// One of the two boards: the one of this machine, or its team's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Which {
    Local,
    Team,
}

/// The field that says so, in payloads, answers and events. An event or an
/// answer without it is of the board of this machine.
pub const BOARD_KEY: &str = "board";
pub const TEAM: &str = "team";

/// Every event name `kanban::on-change` can carry.
pub const CHANGE_EVENTS: [&str; 10] = [
    "ticket.created",
    "ticket.updated",
    "ticket.moved",
    "ticket.deleted",
    "ticket.restored",
    "comment.created",
    PROGRESS_EVENT,
    CONFIG_EVENT,
    PLAN_EVENT,
    WORKING_EVENT,
];

/// A ticket's plan or one of its criteria changed.
pub const PROGRESS_EVENT: &str = "ticket.progress";

/// The configuration was reloaded, so columns or statuses may have changed.
/// It names no ticket, as the two after it.
pub const CONFIG_EVENT: &str = "config.updated";

/// A project, a release or a milestone changed.
pub const PLAN_EVENT: &str = "plan.updated";

/// Who works on which ticket changed.
pub const WORKING_EVENT: &str = "working.updated";

/// How much of the ticket a delivery carries. `full` is the ticket with its
/// comments and activity inline; `summary` is the board-card projection
/// (key, title, status, priority, assignee, labels, order, timestamps,
/// comment_count) — the right choice for an agent that re-reads the ticket
/// with `kanban::ticket::get` anyway.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TicketDetail {
    #[default]
    Full,
    Summary,
}

/// The args of a `kanban::on-change` observer.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeArgs {
    /// Ticket uuid or human key. Omit for every ticket.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_id: Option<String>,
    /// Ticket uuid or human key of a parent: the parent itself and each of its subtasks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// Release id or name: a ticket in the release and a ticket a write just moved out of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_id: Option<String>,
    /// Project id or name: a ticket in the project, a ticket a write just moved out of it, the project itself and its milestones, and who works in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// `full` (default) delivers the whole ticket; `summary` only its board-card fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<TicketDetail>,
    /// Event names to deliver (ticket.created, ticket.updated, ticket.moved,
    /// ticket.deleted, ticket.restored, ticket.progress, comment.created,
    /// config.updated, plan.updated, working.updated). Omit for all but
    /// ticket.progress, plan.updated and working.updated, which only come when named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub events: Option<Vec<String>>,
    /// Only this machine's board (`local`), or only the team's (`team`). Omit for both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<Which>,
}

/// The args of a `kanban::on-comment` observer.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CommentArgs {
    /// Ticket uuid or human key. Give this or `parent_id`; an observer with neither is rejected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_id: Option<String>,
    /// Ticket uuid or human key of a parent: comments on the parent or on any of its subtasks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// Only comments by exactly this author.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Every author except this one — pass your own profile id. On a team board a teammate's agent with the same
    /// profile is another author.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclude_author: Option<String>,
    /// Ignore replies; only top-level comments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_only: Option<bool>,
    /// `full` (default) delivers the whole ticket; `summary` only its board-card fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<TicketDetail>,
}

/// The `ticket` field of a delivery: the whole ticket, or its summary when the
/// observer asked for `ticket: summary`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum TicketPayload {
    Full(Box<TicketView>),
    Summary(Box<TicketSummary>),
}

impl From<TicketView> for TicketPayload {
    fn from(view: TicketView) -> Self {
        TicketPayload::Full(Box::new(view))
    }
}

impl TicketPayload {
    pub fn summarized(&self) -> TicketPayload {
        match self {
            TicketPayload::Full(view) => {
                let (plan, after) = (view.plan.as_ref(), view.after.clone());
                TicketPayload::Summary(Box::new(summarize(&view.ticket, plan, after)))
            }
            TicketPayload::Summary(summary) => TicketPayload::Summary(summary.clone()),
        }
    }

    /// The parent's uuid and, when the payload carries it, its key.
    fn parent(&self) -> Option<(&str, Option<&str>)> {
        match self {
            TicketPayload::Full(view) => view
                .parent
                .as_ref()
                .map(|parent| (parent.id.as_str(), Some(parent.key.as_str()))),
            TicketPayload::Summary(summary) => summary.parent_id.as_deref().map(|id| (id, None)),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChangeEvent {
    pub event: String,
    pub ticket_id: String,
    pub ticket_key: String,
    pub ticket: TicketPayload,
    pub comment: Option<Comment>,
    pub activity: Option<Activity>,
    pub at: String,
    /// The releases the ticket is in or this write took it out of; what a
    /// `release_id` arg matches against. Not part of the event: the call
    /// carries them in its metadata ([`change_metadata`]).
    #[serde(skip)]
    pub releases: Vec<EntityRef>,
    /// The same for a `project_id` arg.
    #[serde(skip)]
    pub projects: Vec<EntityRef>,
    /// The key of the ticket's parent, for a `parent_id` arg.
    #[serde(skip)]
    pub parent_key: Option<String>,
    /// `team` for a change on the team board.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<Which>,
}

/// `config.updated` on `kanban::on-change`: the board's configuration
/// changed. It names no ticket.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ConfigEvent {
    /// Always `config.updated`.
    pub event: String,
    pub at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PlanKind {
    Project,
    Release,
    Milestone,
}

/// `plan.updated` on `kanban::on-change`: a project, a release or a milestone
/// was made, changed or deleted. Read it again to know how it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlanEvent {
    /// Always `plan.updated`.
    pub event: String,
    pub kind: PlanKind,
    /// Id of the project, release or milestone.
    pub id: String,
    /// The project it is, or the one the milestone is of; null for a release.
    pub project_id: Option<String>,
    pub at: String,
    /// The project's names, now and before, for a `project_id` arg; the call's metadata has them.
    #[serde(skip)]
    pub projects: Vec<EntityRef>,
    /// The release's names, now and before, for a `release_id` arg; the call's metadata has them.
    #[serde(skip)]
    pub releases: Vec<EntityRef>,
}

/// `working.updated` on `kanban::on-change`: an agent began or ended its work
/// on a ticket. `kanban::overview::get` says who works on what.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkingEvent {
    /// Always `working.updated`.
    pub event: String,
    /// The projects of the tickets whose worker changed.
    pub project_ids: Vec<String>,
    pub at: String,
    /// The same projects, for a `project_id` arg.
    #[serde(skip)]
    pub projects: Vec<EntityRef>,
}

/// An entity by each name it has and had: an observer may know it by either.
fn names(id: &str, found: [Option<String>; 2]) -> Vec<EntityRef> {
    let [now, before] = found;
    let before = before.filter(|before| now.as_ref() != Some(before));
    now.into_iter()
        .chain(before)
        .map(|name| EntityRef {
            id: id.to_string(),
            name,
        })
        .collect()
}

/// The `plan.updated` events of a write made at `at`: one for each project,
/// release and milestone that differs from how it was. A milestone whose place
/// only moved to make room for another is not told: that other one is.
pub fn plan_events(before: &Board, after: &Board, at: &str) -> Vec<PlanEvent> {
    let project_names = |id: &String| {
        let of = |board: &Board| Some(board.projects.get(id)?.name.clone());
        names(id, [of(after), of(before)])
    };
    let release_names = |id: &String| {
        let of = |board: &Board| Some(board.releases.get(id)?.name.clone());
        names(id, [of(after), of(before)])
    };
    let told = |kind: PlanKind, id: &String, project_id: Option<&String>| PlanEvent {
        event: PLAN_EVENT.to_string(),
        kind,
        id: id.clone(),
        project_id: project_id.cloned(),
        at: at.to_string(),
        projects: project_id.map(project_names).unwrap_or_default(),
        releases: Vec::new(),
    };
    let mut events = Vec::new();
    if !after.projects.same(&before.projects) {
        for (id, project) in after.projects.iter() {
            if before.projects.get(id) != Some(project) {
                events.push(told(PlanKind::Project, id, Some(id)));
            }
        }
    }
    if !after.milestones.same(&before.milestones) {
        for (id, milestone) in after.milestones.iter() {
            let moved_only = before.milestones.get(id).is_some_and(|known| {
                known.updated_at == milestone.updated_at && known.deleted_at == milestone.deleted_at
            });
            if !moved_only {
                events.push(told(PlanKind::Milestone, id, Some(&milestone.project_id)));
            }
        }
    }
    if !after.releases.same(&before.releases) {
        let gone = before
            .releases
            .keys()
            .filter(|id| !after.releases.contains_key(*id));
        let changed = after
            .releases
            .iter()
            .filter(|(id, release)| before.releases.get(*id) != Some(release))
            .map(|(id, _)| id);
        events.extend(changed.chain(gone).map(|id| PlanEvent {
            releases: release_names(id),
            ..told(PlanKind::Release, id, None)
        }));
    }
    events
}

/// What a `kanban::on-change` observer receives: a ticket event, or one that
/// names no ticket. Published as the function's request and response format
/// only.
#[derive(JsonSchema)]
#[serde(untagged)]
#[allow(dead_code, clippy::large_enum_variant)]
enum ChangeDelivery {
    Ticket(ChangeEvent),
    Config(ConfigEvent),
    Plan(PlanEvent),
    Working(WorkingEvent),
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CommentEvent {
    /// Always `comment.created`.
    pub event: String,
    pub ticket_id: String,
    pub ticket_key: String,
    pub ticket: TicketPayload,
    pub comment: Comment,
    pub author: String,
    pub at: String,
    /// `team` for a comment on the team board.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<Which>,
}

/// How many observers each event function has.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
pub struct ObserverCounts {
    pub change: usize,
    pub comment: usize,
}

pub fn observer_counts(iii: &IIIClient) -> ObserverCounts {
    ObserverCounts {
        change: iii.observers(ON_CHANGE_FN).len(),
        comment: iii.observers(ON_COMMENT_FN).len(),
    }
}

fn format<T: JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(T)).unwrap_or(Value::Null)
}

/// Register `kanban::on-change` and `kanban::on-comment` with their hooks.
/// The hooks are set by id first, so they see every observer.
pub fn register(iii: &IIIClient) {
    iii.on_observer_added_for(ON_COMMENT_FN, |obs: Observer| async move {
        let args = obs.args_value();
        if text(args, "ticket_id").is_empty() && text(args, "parent_id").is_empty() {
            return Err(ObserveRejection::new(
                TICKET_OR_PARENT_REQUIRED,
                "kanban::on-comment needs ticket_id or parent_id",
            ));
        }
        Ok(())
    });
    iii.on_observation_match_for(
        ON_CHANGE_FN,
        Match::predicate(|obs, call| wants_change(obs.args_value(), call)),
    );
    iii.on_observation_match_for(
        ON_COMMENT_FN,
        Match::predicate(|obs, call| wants_comment(obs.args_value(), call)),
    );
    iii.on_observation_match_for(
        ON_NOTICE_FN,
        Match::predicate(|obs, call| wants_notice(obs.args_value(), &call.input)),
    );
    for function_id in [ON_CHANGE_FN, ON_COMMENT_FN, ON_NOTICE_FN] {
        let engine = iii.clone();
        iii.on_observation_deliver_for(function_id, move |call: Call, observers: Vec<Observer>| {
            let engine = engine.clone();
            async move { deliver(&engine, call, observers).await }
        });
    }

    iii.register_function(
        ON_CHANGE_FN,
        RegisterFunction::new(|event: Value| Ok::<_, Error>(event))
            .description(
                "Called after every kanban mutation with the whole ticket (parent, subtasks and progress included). Four events are shorter: ticket.progress (a plan or a criterion changed) carries the ticket's summary, config.updated follows a configuration reload, plan.updated { kind, id, project_id } says a project, release or milestone changed, and working.updated { project_ids } that who works on a ticket did. Observe it with args { ticket_id?, parent_id?, release_id?, project_id?, ticket?, events?, board? }: ticket_id and parent_id match the uuid or the human key (parent_id also selects each subtask); release_id and project_id take an id or a name (tickets in it and tickets moved out of it); an observer with ticket_id or parent_id gets no event without a ticket, one with release_id only that release's plan.updated. ticket.progress, plan.updated and working.updated come only to an observer whose events names them; without events, all the others do. A change on the team board is called too, with board: \"team\"; the board arg (local or team) narrows to one board. Each observer's target receives the event, or with ticket: \"summary\" the event with its ticket cut to the board-card fields.",
            )
            .request_format(format::<ChangeDelivery>())
            .response_format(format::<ChangeDelivery>())
            .args_format::<ChangeArgs>()
            .private(),
    );
    iii.register_function(
        ON_COMMENT_FN,
        RegisterFunction::new(|event: Value| Ok::<_, Error>(event))
            .description(
                "Called once per comment created. Observe it with args { ticket_id? | parent_id?, author?, exclude_author?, root_only?, ticket? }: ticket_id is one ticket, parent_id a ticket and all its subtasks (uuid or human key); one of them is required (TICKET_OR_PARENT_REQUIRED). Each observer's target receives the event, or with ticket: \"summary\" the event with its ticket cut to the board-card fields.",
            )
            .request_format(format::<CommentEvent>())
            .response_format(format::<CommentEvent>())
            .args_format::<CommentArgs>()
            .private(),
    );
    iii.register_function(
        ON_NOTICE_FN,
        RegisterFunction::new(|notice: Value| Ok::<_, Error>(notice))
            .description(
                "Called for each change on a board, this machine's or its team's, that asks for the attention of the person of this machine: a ticket assigned to them, a question that waits for them, a mention, a reply in their thread, a comment on their ticket. Observe it to pass notices on, with args { kinds?, board? }. Each observer's target receives the notice; kanban::inbox::list has the ones already made.",
            )
            .request_format(format::<Notice>())
            .response_format(format::<Notice>())
            .args_format::<NoticeArgs>()
            .private(),
    );
}

/// The args of a `kanban::on-notice` observer.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoticeArgs {
    /// Only these kinds: assigned, question, mention, reply, comment. Omit for all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinds: Option<Vec<NoticeKind>>,
    /// Only this machine's board (`local`), or only the team's (`team`). Omit for both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<Which>,
}

/// `kanban::on-notice`'s match hook.
fn wants_notice(args: &Value, notice: &Value) -> bool {
    let kinds = args.get("kinds").and_then(Value::as_array);
    selects_board(args, is_team(notice))
        && kinds.is_none_or(|kinds| kinds.is_empty() || kinds.contains(&notice["kind"]))
}

fn str_at<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn text<'a>(args: &'a Value, key: &str) -> &'a str {
    str_at(args, key).unwrap_or_default().trim()
}

/// An empty reference is no filter; otherwise the uuid or the key, case-insensitively.
pub fn matches_ticket(reference: &str, ticket_id: &str, ticket_key: &str) -> bool {
    let wanted = reference.trim();
    if wanted.is_empty() {
        return true;
    }
    wanted.eq_ignore_ascii_case(ticket_id) || wanted.eq_ignore_ascii_case(ticket_key)
}

/// The ticket an event is about, as observer args select it: its uuid, its
/// key, and its parent's uuid and (when the event carries it) key.
struct Subject<'a> {
    id: &'a str,
    key: &'a str,
    parent: Option<(&'a str, Option<&'a str>)>,
}

impl<'a> Subject<'a> {
    fn new(id: &'a str, key: &'a str, ticket: &'a TicketPayload) -> Self {
        Self {
            id,
            key,
            parent: ticket.parent(),
        }
    }

    /// As [`Subject::new`], read from an event as it is called: the parent of
    /// a whole ticket is `ticket.parent`, of a summary `ticket.parent_id` and
    /// the key in the call's metadata.
    fn of_call(event: &'a Value, metadata: Option<&'a Value>) -> Self {
        let ticket = &event["ticket"];
        let parent = match ticket.get("parent") {
            Some(parent) => str_at(parent, "id").map(|id| (id, str_at(parent, "key"))),
            None => str_at(ticket, "parent_id")
                .map(|id| (id, metadata.and_then(|found| str_at(found, PARENT_KEY)))),
        };
        Self {
            id: str_at(event, "ticket_id").unwrap_or_default(),
            key: str_at(event, "ticket_key").unwrap_or_default(),
            parent,
        }
    }

    fn is(&self, reference: &str) -> bool {
        matches_ticket(reference, self.id, self.key)
    }

    /// The ticket is `reference` itself or a subtask of it (uuid or key).
    fn in_family(&self, reference: &str) -> bool {
        self.is(reference)
            || self
                .parent
                .is_some_and(|(id, key)| matches_ticket(reference, id, key.unwrap_or_default()))
    }
}

/// The events an observer gets only when its `events` names them. A plan is
/// written as often as once a minute, maybe by the very agent that is observing,
/// and whoever observed the board before there were plans asked for none.
const ASKED_FOR: [&str; 3] = [PROGRESS_EVENT, PLAN_EVENT, WORKING_EVENT];

/// An `events` arg narrows by event name; absent or empty, every event but the
/// ones that are [`ASKED_FOR`].
fn selects_event(args: &Value, event: &str) -> bool {
    let mut names = args
        .get("events")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .peekable();
    match names.peek() {
        None => !ASKED_FOR.contains(&event),
        Some(_) => names.any(|name| name == event),
    }
}

/// Whether the entity an arg names is among `found` (id, name); an empty arg
/// names none and is no filter.
fn selects_entity<'r>(wanted: &str, found: impl IntoIterator<Item = (&'r str, &'r str)>) -> bool {
    wanted.is_empty()
        || found
            .into_iter()
            .any(|(id, name)| wanted.eq_ignore_ascii_case(id) || same_name(wanted, name))
}

fn pairs(found: &[EntityRef]) -> impl Iterator<Item = (&str, &str)> {
    found
        .iter()
        .map(|entity| (entity.id.as_str(), entity.name.as_str()))
}

/// The entities a call's metadata lists under `key`, as (id, name).
fn listed<'a>(call: &'a Call, key: &str) -> impl Iterator<Item = (&'a str, &'a str)> {
    call.metadata
        .as_ref()
        .and_then(|metadata| metadata.get(key))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|entity| {
            (
                str_at(entity, "id").unwrap_or_default(),
                str_at(entity, "name").unwrap_or_default(),
            )
        })
}

/// A `board` arg narrows to one board; `team` says the event is of the team's.
fn selects_board(args: &Value, team: bool) -> bool {
    match text(args, BOARD_KEY) {
        "" => true,
        wanted => (wanted == TEAM) == team,
    }
}

fn is_team(event: &Value) -> bool {
    str_at(event, BOARD_KEY) == Some(TEAM)
}

fn selects_change<'r>(
    args: &Value,
    event: &str,
    subject: &Subject<'_>,
    releases: impl IntoIterator<Item = (&'r str, &'r str)>,
    projects: impl IntoIterator<Item = (&'r str, &'r str)>,
) -> bool {
    if !subject.is(text(args, "ticket_id")) {
        return false;
    }
    let parent = text(args, "parent_id");
    if !parent.is_empty() && !subject.in_family(parent) {
        return false;
    }
    selects_entity(text(args, "release_id"), releases)
        && selects_entity(text(args, "project_id"), projects)
        && selects_event(args, event)
}

/// Whether an observer with these args wants this ticket event.
pub fn matches_change(args: &Value, event: &ChangeEvent) -> bool {
    let mut subject = Subject::new(&event.ticket_id, &event.ticket_key, &event.ticket);
    if let Some((_, key @ None)) = &mut subject.parent {
        *key = event.parent_key.as_deref();
    }
    selects_board(args, event.board == Some(Which::Team))
        && selects_change(
            args,
            &event.event,
            &subject,
            pairs(&event.releases),
            pairs(&event.projects),
        )
}

fn names_a_ticket(args: &Value) -> bool {
    ["ticket_id", "parent_id"]
        .iter()
        .any(|key| !text(args, key).is_empty())
}

/// `config.updated` names no ticket: an observer that selects one (or a
/// parent or release) never gets it; `events` still narrows. One of a project
/// does: it draws the project's columns.
pub fn matches_config(args: &Value) -> bool {
    !names_a_ticket(args)
        && text(args, "release_id").is_empty()
        && selects_event(args, CONFIG_EVENT)
}

/// `plan.updated` reaches an observer of that project or that release, and one
/// that selects neither.
fn selects_plan<'r>(
    args: &Value,
    releases: impl IntoIterator<Item = (&'r str, &'r str)>,
    projects: impl IntoIterator<Item = (&'r str, &'r str)>,
) -> bool {
    !names_a_ticket(args)
        && selects_entity(text(args, "release_id"), releases)
        && selects_entity(text(args, "project_id"), projects)
        && selects_event(args, PLAN_EVENT)
}

pub fn matches_plan(args: &Value, event: &PlanEvent) -> bool {
    selects_plan(args, pairs(&event.releases), pairs(&event.projects))
}

/// `working.updated` reaches an observer of one of its projects, and one that
/// selects none.
fn selects_working<'r>(
    args: &Value,
    projects: impl IntoIterator<Item = (&'r str, &'r str)>,
) -> bool {
    !names_a_ticket(args)
        && text(args, "release_id").is_empty()
        && selects_entity(text(args, "project_id"), projects)
        && selects_event(args, WORKING_EVENT)
}

pub fn matches_working(args: &Value, event: &WorkingEvent) -> bool {
    selects_working(args, pairs(&event.projects))
}

/// `kanban::on-change`'s match hook: whether an observer with these args
/// wants this call. It reads the event where it lies, with the releases from
/// the call's metadata, so choosing an observer copies nothing.
pub fn wants_change(args: &Value, call: &Call) -> bool {
    let event = str_at(&call.input, "event").unwrap_or_default();
    if !selects_board(args, is_team(&call.input)) {
        return false;
    }
    let projects = listed(call, PROJECTS_KEY);
    match event {
        CONFIG_EVENT => matches_config(args),
        PLAN_EVENT => selects_plan(args, listed(call, RELEASES_KEY), projects),
        WORKING_EVENT => selects_working(args, projects),
        _ => selects_change(
            args,
            event,
            &Subject::of_call(&call.input, call.metadata.as_ref()),
            listed(call, RELEASES_KEY),
            projects,
        ),
    }
}

/// `mine`: the author, when it is an agent, runs on this machine.
fn selects_comment(
    args: &Value,
    subject: &Subject<'_>,
    author: &str,
    mine: bool,
    reply: bool,
) -> bool {
    let (reference, parent) = (text(args, "ticket_id"), text(args, "parent_id"));
    if reference.is_empty() && parent.is_empty() {
        return false;
    }
    if !subject.is(reference) {
        return false;
    }
    if !parent.is_empty() && !subject.in_family(parent) {
        return false;
    }
    let wanted = text(args, "author");
    if !wanted.is_empty() && author != wanted {
        return false;
    }
    let excluded = text(args, "exclude_author");
    if !excluded.is_empty() && author == excluded && mine {
        return false;
    }
    !(reply && args.get("root_only").and_then(Value::as_bool) == Some(true))
}

/// Whether an owner, as this machine reads it, is this machine: a teammate's
/// agent always carries a name.
fn is_mine(owner: Option<&str>) -> bool {
    owner.is_none_or(|owner| owner == ME)
}

/// Whether an observer with these args wants this comment.
pub fn matches_comment(args: &Value, event: &CommentEvent) -> bool {
    selects_comment(
        args,
        &Subject::new(&event.ticket_id, &event.ticket_key, &event.ticket),
        &event.author,
        is_mine(event.comment.owner.as_deref()),
        event.comment.parent_id.is_some(),
    )
}

/// `kanban::on-comment`'s match hook: whether an observer with these args
/// wants this call, read where the event lies.
pub fn wants_comment(args: &Value, call: &Call) -> bool {
    let input = &call.input;
    let comment = &input["comment"];
    selects_comment(
        args,
        &Subject::of_call(input, call.metadata.as_ref()),
        str_at(input, "author").unwrap_or_default(),
        is_mine(str_at(comment, "owner")),
        str_at(comment, "parent_id").is_some(),
    )
}

/// Whether an observer asked for the summary-sized payload.
pub fn wants_summary(args: &Value) -> bool {
    args.get("ticket").and_then(Value::as_str) == Some("summary")
}

/// The two wire shapes of one event: `full` as serialized, `summary` with the
/// `ticket` field replaced by its board-card projection.
pub fn payloads<T: Serialize>(event: &T, ticket: &TicketPayload) -> Result<(Value, Value), String> {
    let full = serde_json::to_value(event).map_err(|e| e.to_string())?;
    let summary = with_summary(full.clone(), ticket)?;
    Ok((full, summary))
}

fn with_summary(mut event: Value, ticket: &TicketPayload) -> Result<Value, String> {
    event["ticket"] = serde_json::to_value(ticket.summarized()).map_err(|e| e.to_string())?;
    Ok(event)
}

/// The summary-sized form of an event as it is called; one that carries no
/// ticket stays as it is.
fn summary_of(event: &Value) -> Result<Value, Error> {
    let Some(ticket) = event.get("ticket") else {
        return Ok(event.clone());
    };
    let ticket: TicketPayload = serde_json::from_value(ticket.clone())
        .map_err(|e| Error::Handler(format!("kanban event ticket: {e}")))?;
    with_summary(event.clone(), &ticket).map_err(Error::Handler)
}

/// Call `obs`'s target with `payload` through the observer, fire-and-forget.
async fn call_through(iii: &IIIClient, obs: &Observer, payload: Value) {
    let request = CallRequest::observer(obs, payload).action(CallAction::Void);
    if let Err(error) = iii.call(request).await {
        tracing::warn!(
            function_id = obs.function_id(),
            observer_id = obs.id(),
            target = obs.target(),
            error = %error,
            "kanban event delivery failed"
        );
    }
}

/// The deliver hook of both functions: every matched observer whose filters
/// match the call gets the event through itself, the summary-sized form when
/// its args say `ticket: summary`. The caller gets the event back.
async fn deliver(iii: &IIIClient, call: Call, observers: Vec<Observer>) -> Result<Value, Error> {
    let chosen: Vec<&Observer> = observers.iter().filter(|obs| obs.matches(&call)).collect();
    let summary = if chosen.iter().any(|obs| wants_summary(obs.args_value())) {
        Some(summary_of(&call.input)?)
    } else {
        None
    };
    for obs in chosen {
        let payload = match &summary {
            Some(summary) if wants_summary(obs.args_value()) => summary.clone(),
            _ => call.input.clone(),
        };
        call_through(iii, obs, payload).await;
    }
    Ok(call.input)
}

/// The metadata a `kanban::on-change` call carries: the releases and projects
/// the match hook selects `release_id` and `project_id` observers by, and the
/// parent's key when the ticket is only a summary.
pub fn change_metadata(event: &ChangeEvent) -> Option<Value> {
    let mut metadata = serde_json::Map::new();
    if !event.releases.is_empty() {
        metadata.insert(RELEASES_KEY.into(), json!(event.releases));
    }
    if !event.projects.is_empty() {
        metadata.insert(PROJECTS_KEY.into(), json!(event.projects));
    }
    if let Some(key) = &event.parent_key {
        metadata.insert(PARENT_KEY.into(), json!(key));
    }
    (!metadata.is_empty()).then(|| metadata.into())
}

fn projects_metadata(projects: &[EntityRef]) -> Option<Value> {
    (!projects.is_empty()).then(|| json!({ PROJECTS_KEY: projects }))
}

/// Call `function_id` with the event, fire-and-forget: the call runs on its
/// own task, so the mutation that produced it is not held by its observers,
/// and it names the writing handler as its caller.
async fn emit(iii: &IIIClient, function_id: &'static str, payload: Value, metadata: Option<Value>) {
    let mut request = CallRequestWithMetadata::from(CallRequest::new(function_id, payload))
        .action(CallAction::Void);
    if let Some(metadata) = metadata {
        request = request.metadata(metadata);
    }
    if let Err(error) = iii.call(request).await {
        tracing::warn!(function_id, error = %error, "kanban event call failed");
    }
}

fn config_event() -> Value {
    json!({ "event": CONFIG_EVENT, "at": crate::board::now() })
}

pub fn is_config(change: &Value) -> bool {
    change["event"] == CONFIG_EVENT
}

/// Call `kanban::on-change` with an event that names no ticket, when anything
/// observes it.
async fn emit_untold(iii: &IIIClient, event: Value, metadata: Option<Value>) {
    if iii.is_observed(ON_CHANGE_FN) {
        emit(iii, ON_CHANGE_FN, event, metadata).await;
    }
}

/// The same, here and on the machines of the team.
async fn announce_untold(ctx: &Ctx, event: &impl Serialize, metadata: Option<Value>) {
    match serde_json::to_value(event) {
        Ok(event) => {
            ctx.team.push(ctx, &event, metadata.as_ref()).await;
            emit_untold(&ctx.iii, event, metadata).await;
        }
        Err(error) => tracing::error!(%error, "kanban event failed to serialize"),
    }
}

/// `plan.updated`.
pub async fn announce_plan(ctx: &Ctx, event: &PlanEvent) {
    let metadata = match event.releases.is_empty() {
        true => projects_metadata(&event.projects),
        false => Some(json!({ RELEASES_KEY: event.releases })),
    };
    announce_untold(ctx, event, metadata).await;
}

/// `working.updated`.
pub async fn announce_working(ctx: &Ctx, event: &WorkingEvent) {
    announce_untold(ctx, event, projects_metadata(&event.projects)).await;
}

/// Tell the `kanban::on-change` observers of this engine that select no
/// ticket that the configuration changed.
pub async fn emit_config_updated(iii: &IIIClient) {
    emit_untold(iii, config_event(), None).await;
}

/// [`emit_config_updated`], here and on the machines of the team: whatever
/// they show of this board has to be read again.
pub async fn announce_reload(ctx: &Ctx) {
    announce_untold(ctx, &config_event(), None).await;
}

/// Whether anyone hears of a change, here or on the machines of the team.
pub fn anyone_listens(ctx: &Ctx) -> bool {
    [ON_CHANGE_FN, ON_COMMENT_FN, ON_NOTICE_FN]
        .iter()
        .any(|id| ctx.iii.is_observed(id))
        || ctx.team.is_followed()
}

/// Everything that follows a write to the board of this machine: the event
/// functions here, the same change on the machines of the team, and what it
/// means for the person of this one.
pub async fn announce(ctx: &Ctx, change: &ChangeEvent) {
    let payload = match serde_json::to_value(change) {
        Ok(payload) => payload,
        Err(error) => {
            tracing::error!(%error, "kanban change event failed to serialize");
            return;
        }
    };
    let metadata = change_metadata(change);
    ctx.team.push(ctx, &payload, metadata.as_ref()).await;
    let team = ctx.members.roster();
    let handle = team.host.as_deref().unwrap_or_default();
    tell(&ctx.iii, payload, metadata, handle, &team.people()).await;
}

/// The `kanban::on-comment` event a `comment.created` change carries: the same
/// ticket and comment under that function's shape.
fn comment_of(change: &Value) -> Option<Value> {
    let comment = change
        .get("comment")
        .filter(|comment| comment.is_object())?;
    if str_at(change, "event") != Some("comment.created") {
        return None;
    }
    let mut event = json!({
        "event": "comment.created",
        "ticket_id": change["ticket_id"],
        "ticket_key": change["ticket_key"],
        "ticket": change["ticket"],
        "comment": comment,
        "author": comment["author"],
        "at": change["at"],
    });
    if let Some(board) = change.get(BOARD_KEY) {
        event[BOARD_KEY] = board.clone();
    }
    Some(event)
}

/// Call the event functions of this engine with a change of either board.
/// `handle` is what the person of this machine is called on that board, and
/// `people` who else is a person on it.
async fn tell(
    iii: &IIIClient,
    change: Value,
    metadata: Option<Value>,
    handle: &str,
    people: &[String],
) {
    let comment = iii
        .is_observed(ON_COMMENT_FN)
        .then(|| comment_of(&change))
        .flatten();
    if iii.is_observed(ON_NOTICE_FN) {
        for notice in inbox::notices_of_change(&change, handle, people) {
            emit(iii, ON_NOTICE_FN, notice, None).await;
        }
    }
    if iii.is_observed(ON_CHANGE_FN) {
        emit(iii, ON_CHANGE_FN, change, metadata).await;
    }
    if let Some(comment) = comment {
        emit(iii, ON_COMMENT_FN, comment, None).await;
    }
}

/// A change its server pushed from the team board, called here as if the
/// write had been made on this machine, with `board: "team"`.
pub async fn relay(iii: &IIIClient, mut change: Value, handle: &str) {
    let Some(fields) = change.as_object_mut() else {
        return;
    };
    let metadata = fields.remove(METADATA_KEY);
    fields.insert(BOARD_KEY.into(), json!(TEAM));
    tell(iii, change, metadata, handle, &[]).await;
}

/// How a change is pushed to a machine of the team: the event, and what its
/// own observers select it by.
pub fn pushed(change: &Value, metadata: Option<&Value>) -> Value {
    let mut change = change.clone();
    if let Some(metadata) = metadata {
        change[METADATA_KEY] = metadata.clone();
    }
    change
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_comment_change_holds_the_whole_comment_event() {
        let change = json!({
            "event": "comment.created",
            "ticket_id": "u-1",
            "ticket_key": "KAN-1",
            "ticket": { "id": "u-1" },
            "comment": { "id": "c-1", "author": "ana", "parent_id": null },
            "activity": { "seq": 2 },
            "at": "now",
        });
        assert_eq!(
            comment_of(&change).unwrap(),
            json!({
                "event": "comment.created",
                "ticket_id": "u-1",
                "ticket_key": "KAN-1",
                "ticket": { "id": "u-1" },
                "comment": { "id": "c-1", "author": "ana", "parent_id": null },
                "author": "ana",
                "at": "now",
            })
        );
        assert_eq!(
            comment_of(&json!({ "event": "config.updated", "at": "now" })),
            None
        );
        assert_eq!(
            comment_of(&json!({ "event": "ticket.moved", "comment": null })),
            None
        );
    }

    fn call_of(input: Value, metadata: Option<Value>) -> Call {
        Call {
            input,
            metadata,
            ..Call::default()
        }
    }

    #[test]
    fn change_format_admits_the_config_event() {
        let schema = serde_json::to_value(schemars::schema_for!(ChangeDelivery)).unwrap();
        let variants = schema["anyOf"]
            .as_array()
            .expect("one schema per delivery shape");
        assert_eq!(variants.len(), 4);
    }

    #[test]
    fn config_event_reaches_unfiltered_observers_only() {
        assert!(matches_config(&json!({})));
        assert!(matches_config(
            &json!({ "events": ["config.updated", "ticket.moved"] })
        ));
        assert!(!matches_config(&json!({ "events": ["ticket.moved"] })));
        assert!(!matches_config(&json!({ "ticket_id": "KAN-1" })));
        assert!(!matches_config(&json!({ "parent_id": "KAN-1" })));
        assert!(!matches_config(&json!({ "release_id": "r1" })));
        assert!(matches_config(&json!({ "ticket_id": "  " })));

        let config = call_of(json!({ "event": CONFIG_EVENT, "at": "now" }), None);
        assert!(wants_change(&json!({}), &config));
        assert!(!wants_change(&json!({ "ticket_id": "KAN-1" }), &config));
    }

    #[test]
    fn the_match_hook_reads_parents_of_whole_tickets_and_summaries() {
        let whole = call_of(
            json!({
                "event": "ticket.updated",
                "ticket_id": "u-2",
                "ticket_key": "KAN-2",
                "ticket": { "parent": { "id": "u-1", "key": "KAN-1" } },
            }),
            None,
        );
        assert!(wants_change(&json!({ "parent_id": "kan-1" }), &whole));
        assert!(wants_change(&json!({ "parent_id": "u-1" }), &whole));
        assert!(!wants_change(&json!({ "parent_id": "KAN-3" }), &whole));

        let summary = call_of(
            json!({
                "event": "ticket.updated",
                "ticket_id": "u-2",
                "ticket_key": "KAN-2",
                "ticket": { "parent_id": "u-1" },
            }),
            None,
        );
        assert!(wants_change(&json!({ "parent_id": "u-1" }), &summary));
        assert!(
            !wants_change(&json!({ "parent_id": "KAN-1" }), &summary),
            "a summary carries no parent key"
        );
    }

    #[test]
    fn the_match_hook_takes_releases_from_the_call_metadata() {
        let input = json!({ "event": "ticket.moved", "ticket_id": "u-1", "ticket_key": "KAN-1", "ticket": {} });
        let moved = call_of(
            input.clone(),
            Some(json!({ "releases": [{ "id": "r-2", "name": "Phase 2" }] })),
        );
        assert!(wants_change(&json!({ "release_id": "phase 2" }), &moved));
        assert!(wants_change(&json!({ "release_id": "r-2" }), &moved));
        assert!(!wants_change(&json!({ "release_id": "Phase 3" }), &moved));
        assert!(!wants_change(
            &json!({ "release_id": "Phase 2" }),
            &call_of(input, None)
        ));
    }

    #[test]
    fn the_comment_match_hook_reads_author_and_thread() {
        let reply = call_of(
            json!({
                "event": "comment.created",
                "ticket_id": "u-1",
                "ticket_key": "KAN-1",
                "ticket": {},
                "comment": { "parent_id": "c-0" },
                "author": "tech-lead",
            }),
            None,
        );
        assert!(wants_comment(&json!({ "ticket_id": "KAN-1" }), &reply));
        assert!(!wants_comment(&json!({}), &reply));
        assert!(!wants_comment(
            &json!({ "ticket_id": "KAN-1", "root_only": true }),
            &reply
        ));
        assert!(!wants_comment(
            &json!({ "ticket_id": "KAN-1", "exclude_author": "tech-lead" }),
            &reply
        ));
        assert!(wants_comment(
            &json!({ "ticket_id": "KAN-1", "author": "tech-lead" }),
            &reply
        ));
    }

    #[test]
    fn a_config_event_has_no_ticket_to_summarize() {
        let event = json!({ "event": CONFIG_EVENT, "at": "now" });
        assert_eq!(summary_of(&event).unwrap(), event);
    }
}
