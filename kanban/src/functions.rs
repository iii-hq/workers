//! The `kanban::*` function catalog: typed request/response structs and the
//! handlers that route every mutation through the store and then call the
//! event functions (`kanban::on-change`, `kanban::on-comment`).

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use mention_contract::{
    MentionGetRequest, MentionSearchRequest, MentionSearchResponse, MentionView,
};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::after::{self, Tied};
use crate::agents::{self, AgentList};
use crate::board::{
    self, ActivityFilter, BoardContext, CommentFilter, CreateCommentInput, CreateTicketInput,
    TicketBrief, TicketFilter, TicketRow, TicketView, UpdatePatch, row, row_at, ticket_view,
    view_of,
};
use crate::choices;
use crate::config::{Column, KanbanConfig};
use crate::criteria::CriterionInput;
use crate::days::Offset;
use crate::events::{
    self, BOARD_KEY, ChangeEvent, ObserverCounts, PROGRESS_EVENT, TicketPayload, Which,
    observer_counts, plan_events,
};
use crate::for_you::{Person, need};
use crate::limits;
use crate::mentions;
use crate::milestones::{self, MilestoneRef};
use crate::overview::{self, MilestoneRow};
use crate::plan::{
    self, Buckets, ConvertInput, ConvertInto, EntityView, ProjectFields, ProjectView,
    ReleaseFields, ReleaseView,
};
use crate::progress;
use crate::remote::Link;
use crate::route::{self, Place};
use crate::schedule;
use crate::session_links::{self, Said};
use crate::session_project;
use crate::stages::Stage;
use crate::store::{
    Activity, Board, BoardStore, Comment, ConfigCell, Pill, Refused, Ticket, config_snapshot,
};
use crate::working::{AtWork, Moment};
use crate::{backup, inbox, members, questions, remote, share, team};

pub const FUNCTION_IDS: [&str; 67] = [
    "kanban::config::info",
    "kanban::board::get",
    "kanban::board::rekey",
    "kanban::overview::get",
    "kanban::ticket::create",
    "kanban::ticket::get",
    route::LOOKUP_FN,
    "kanban::ticket::list",
    "kanban::ticket::links",
    "kanban::ticket::update",
    "kanban::ticket::claim",
    "kanban::ticket::move",
    "kanban::ticket::delete",
    "kanban::ticket::restore",
    "kanban::ticket::criterion",
    "kanban::ticket::plan",
    "kanban::comment::create",
    "kanban::comment::list",
    "kanban::activity::list",
    "kanban::question::answer",
    "kanban::question::list",
    "kanban::question::record",
    "kanban::sessions::links",
    session_project::PROJECT_FN,
    "kanban::agent::list",
    "kanban::project::list",
    "kanban::project::create",
    "kanban::project::update",
    "kanban::project::archive",
    "kanban::project::restore",
    "kanban::project::agents",
    choices::PROJECTS_FN,
    "kanban::milestone::list",
    "kanban::milestone::get",
    "kanban::milestone::create",
    "kanban::milestone::update",
    "kanban::milestone::complete",
    "kanban::milestone::reopen",
    "kanban::milestone::delete",
    choices::MILESTONES_FN,
    "kanban::release::list",
    "kanban::release::create",
    "kanban::release::update",
    "kanban::release::ship",
    "kanban::release::reopen",
    "kanban::release::delete",
    "kanban::label::convert",
    mentions::SEARCH_FN,
    mentions::GET_FN,
    mentions::PROJECT_SEARCH_FN,
    mentions::PROJECT_GET_FN,
    mentions::MILESTONE_SEARCH_FN,
    mentions::MILESTONE_GET_FN,
    "kanban::inbox::list",
    "kanban::inbox::read",
    "kanban::member::list",
    "kanban::member::invite",
    "kanban::member::remove",
    "kanban::team::setup",
    "kanban::team::join",
    "kanban::team::leave",
    "kanban::team::share",
    team::HELLO_FN,
    team::CALL_FN,
    "kanban::backup::list",
    "kanban::backup::create",
    "kanban::backup::restore",
];

/// What carries a token or an invite, and all that the team reads and writes.
/// Who may call a function through rbac-proxy may observe it too, so every
/// member would read what the others send here.
const UNOBSERVABLE: [&str; 4] = [
    team::HELLO_FN,
    team::CALL_FN,
    "kanban::team::join",
    "kanban::member::invite",
];

/// What only the person of this machine does. The permission files are advice
/// to a gate, and a chat with full access has none, so an agent's turn is
/// refused here ([`crate::session_links::by_agent`]). The workers that call for
/// an agent (`fp`, `code-runner`, `cockpit`) refuse the same ones; a test compares
/// them.
pub const PERSONS: [&str; 10] = [
    "kanban::board::rekey",
    "kanban::inbox::read",
    "kanban::member::invite",
    "kanban::member::remove",
    "kanban::team::setup",
    "kanban::team::join",
    "kanban::team::leave",
    "kanban::team::share",
    "kanban::backup::create",
    "kanban::backup::restore",
];
/// What takes the caller's own conversation in `session_id` ([`Said`], and a question an agent records), which it says
/// in its metadata. `kanban::sessions::*` isn't here: the `session_id` it takes is anybody's.
pub const SAYING: [&str; 14] = [
    "kanban::comment::create",
    "kanban::milestone::complete",
    "kanban::milestone::create",
    "kanban::milestone::delete",
    "kanban::milestone::reopen",
    "kanban::milestone::update",
    "kanban::project::agents",
    "kanban::question::record",
    "kanban::ticket::claim",
    "kanban::ticket::create",
    "kanban::ticket::criterion",
    "kanban::ticket::move",
    "kanban::ticket::plan",
    "kanban::ticket::update",
];

/// The code of one of [`PERSONS`] in an agent's turn, as `identity` has it.
pub const PERSON_ONLY: &str = "PERSON_ONLY";

type Handler = Box<
    dyn Fn(Arc<Ctx>, Value) -> Pin<Box<dyn Future<Output = Result<Value, Error>> + Send>>
        + Send
        + Sync,
>;
/// A handler that a machine of the team can reach ([`crate::team::serve`]).
pub type Door = Arc<Handler>;

pub struct Ctx {
    pub iii: Arc<IIIClient>,
    pub store: BoardStore,
    pub config: ConfigCell,
    /// The entry of `config` in the configuration worker.
    pub config_id: &'static str,
    /// Board dispatch ([`crate::dispatch`]): poked after every write.
    pub dispatch: crate::dispatch::Dispatcher,
    /// The team board, when the configuration names one ([`crate::remote`]).
    pub remote: crate::remote::Remote,
    /// Who works on this machine's board from theirs ([`crate::members`]),
    pub members: members::Members,
    /// and which of their machines are connected ([`crate::team`]).
    pub team: team::Team,
    /// Held while what a person has seen is written ([`crate::inbox`]).
    pub inbox: tokio::sync::Mutex<()>,
    /// Who works on which ticket ([`crate::working`]): poked after every write.
    pub working: crate::working::Watch,
    /// What was answered about the projects of conversations ([`crate::session_project`]).
    pub session_projects: session_project::Watch,
    doors: RwLock<HashMap<&'static str, Door>>,
}

impl Ctx {
    pub fn new(iii: Arc<IIIClient>, config: ConfigCell) -> Self {
        Self {
            iii,
            store: BoardStore::new(config.clone()),
            members: Default::default(),
            config,
            config_id: crate::configuration::config_id(),
            dispatch: Default::default(),
            working: Default::default(),
            session_projects: Default::default(),
            remote: Default::default(),
            team: Default::default(),
            inbox: Default::default(),
            doors: Default::default(),
        }
    }

    pub(crate) fn handler(&self, function_id: &str) -> Option<Door> {
        let doors = self.doors.read().unwrap_or_else(|p| p.into_inner());
        doors.get(function_id).cloned()
    }
}

/* ── requests ─────────────────────────────────────────────────────────── */

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct Empty {}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct BoardGetInput {
    /// Include soft-deleted tickets. Default false.
    #[serde(default)]
    pub include_deleted: bool,
    /// Only these column ids (board order kept). Omit for every column.
    #[serde(default)]
    pub statuses: Option<Vec<String>>,
    /// Only tickets updated after this ISO timestamp — what changed since your last read.
    #[serde(default)]
    pub updated_since: Option<String>,
    /// At most this many tickets per column, from the top of the column (after `offset`).
    #[serde(default)]
    pub limit: Option<u64>,
    /// Skip this many tickets of each column before `limit`: the next page of a long column starts at the rows you have. Each column's `total` says how many there are.
    #[serde(default)]
    pub offset: Option<u64>,
    /// Return the compact row (id, key, title, status, priority, assignee, comment_count, open_questions) instead of the full summary.
    #[serde(default)]
    pub compact: bool,
    /// Only the subtasks of this ticket (uuid or key); empty string = tickets that are not subtasks.
    #[serde(default)]
    pub parent_id: Option<String>,
    /// Only tickets in this project (id or name); empty string = tickets in no project.
    #[serde(default)]
    pub project_id: Option<String>,
    /// Only tickets in this release (id or name); empty string = tickets in no release.
    #[serde(default)]
    pub release_id: Option<String>,
    /// Whose days the milestones' dates are: the name of a timezone, as America/Sao_Paulo. Default UTC.
    #[serde(default)]
    pub zone: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TicketCreateInput {
    /// Required.
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Column id; defaults to the configured default_status.
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub priority: Option<String>,
    /// Agent profile id.
    #[serde(default)]
    pub assignee: Option<String>,
    #[serde(default)]
    pub labels: Option<Vec<String>>,
    /// Badges to show on the card: `[{ "icon": "calendar", "text": "Fri 17:00" }]`; `icon` is a lucide icon name.
    #[serde(default)]
    pub pills: Option<Vec<Pill>>,
    /// Make the new ticket a subtask of this ticket (uuid or key). The parent must be live and not a subtask itself.
    #[serde(default)]
    pub parent: Option<String>,
    /// Project id or name. An archived project refuses new tickets.
    #[serde(default)]
    pub project: Option<String>,
    /// Release id or name.
    #[serde(default)]
    pub release: Option<String>,
    /// Milestones of the ticket's project (id or name) it is a part of. Without a project, the ticket gets the milestone's.
    #[serde(default)]
    pub milestones: Option<Vec<String>>,
    /// The day it should be done, `YYYY-MM-DD`.
    #[serde(default)]
    pub due_at: Option<String>,
    /// What done means: one line each, something that can be checked ("Refuses a wrong signature").
    #[serde(default)]
    pub criteria: Option<Vec<CriterionInput>>,
    /// Tickets it comes after (uuid or key), at most 10, of any project. It only informs: nothing is held back.
    #[serde(default)]
    pub after: Option<Vec<String>>,
    /// Who is making the change. Defaults to `user`.
    #[serde(default)]
    pub actor: Option<String>,
    /// Return the compact row (id, key, title, status, priority, assignee, comment_count, open_questions) instead of the full ticket.
    #[serde(default)]
    pub compact: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TicketGetInput {
    /// Ticket uuid or human-readable key (KAN-1, case-insensitive).
    pub id: String,
}

/// Most keys one `kanban::ticket::lookup` call takes.
pub const LOOKUP_MAX_KEYS: usize = 100;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TicketLookupInput {
    /// Ticket keys (KAN-1, case-insensitive), 1 to 100. A ticket uuid works too.
    #[schemars(length(min = 1, max = 100))]
    pub keys: Vec<String>,
    /// Answer soft-deleted tickets too, with their `deleted_at`. Default false: they are `missing`.
    #[serde(default)]
    pub include_deleted: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TicketLinksInput {
    /// Ticket uuid or human-readable key (KAN-1, case-insensitive).
    pub id: String,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct TicketListInput {
    /// Column id.
    #[serde(default)]
    pub status: Option<String>,
    /// Agent profile id; empty string matches unassigned.
    #[serde(default)]
    pub assignee: Option<String>,
    #[serde(default)]
    pub include_deleted: bool,
    /// Only tickets updated after this ISO timestamp.
    #[serde(default)]
    pub updated_since: Option<String>,
    /// At most this many tickets (after `offset`), in the order of `sort`.
    #[serde(default)]
    pub limit: Option<u64>,
    /// Skip this many tickets before `limit`: the next page starts at the rows you have. `total` says how many there are.
    #[serde(default)]
    pub offset: Option<u64>,
    /// Return the compact row (id, key, title, status, priority, assignee, comment_count, open_questions) instead of the full summary.
    #[serde(default)]
    pub compact: bool,
    /// Only the subtasks of this ticket (uuid or key); empty string = tickets that are not subtasks.
    #[serde(default)]
    pub parent_id: Option<String>,
    /// Only tickets in this project (id or name); empty string = tickets in no project.
    #[serde(default)]
    pub project_id: Option<String>,
    /// Only tickets in this release (id or name); empty string = tickets in no release.
    #[serde(default)]
    pub release_id: Option<String>,
    /// Only tickets in this milestone (its id, or its name with `project_id`); empty string = tickets in no milestone.
    #[serde(default)]
    pub milestone_id: Option<String>,
    /// Only tickets in one of these columns (ids).
    #[serde(default)]
    pub statuses: Option<Vec<String>>,
    /// Only tickets in a column that means one of these: todo, doing, review, done, canceled. `["todo", "doing", "review"]` are the open ones.
    #[serde(default)]
    pub stages: Option<Vec<Stage>>,
    /// Only tickets of one of these agent profiles (ids, or `user`); an empty string among them matches unassigned.
    #[serde(default)]
    pub assignees: Option<Vec<String>>,
    /// Only what waits for the person: a ticket with an open question, one in review with every criterion met and nobody on it, and one of theirs (`user`) due within 7 days or late.
    #[serde(default)]
    pub needs_you: bool,
    /// Default `board`.
    #[serde(default)]
    pub sort: TicketSort,
    /// Whose days a due date is in: the name of a timezone, as America/Sao_Paulo. Default UTC.
    #[serde(default)]
    pub zone: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TicketSort {
    /// Their place in the columns.
    #[default]
    Board,
    /// The last changed first.
    Updated,
    /// The highest priority first.
    Priority,
    /// What waits for the person first (questions, then what is ready, then theirs), then what is worked on now, then what is nearest to done; done and canceled last.
    NeedsYou,
}

pub(crate) fn double_option<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    de: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(de).map(Some)
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TicketUpdateInput {
    /// Ticket uuid or human-readable key (KAN-1, case-insensitive).
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub priority: Option<String>,
    /// Agent profile id, or null to unassign.
    #[serde(default, deserialize_with = "double_option")]
    pub assignee: Option<Option<String>>,
    /// Replaces the whole label set. Prefer add_labels / remove_labels: they edit the labels the ticket has when the write runs, so concurrent label edits do not overwrite each other.
    #[serde(default)]
    pub labels: Option<Vec<String>>,
    /// Labels to add to the current ones; one already present (ASCII case ignored) is skipped. Applied after `labels` and `remove_labels`.
    #[serde(default)]
    pub add_labels: Option<Vec<String>>,
    /// Labels to drop from the current ones (ASCII case ignored). Applied after `labels`, before `add_labels`.
    #[serde(default)]
    pub remove_labels: Option<Vec<String>>,
    /// Replaces every badge on the card: `[{ "icon": "alarm-clock", "text": "09:00" }]`; `icon` is a lucide icon name. `[]` clears them.
    #[serde(default)]
    pub pills: Option<Vec<Pill>>,
    /// Ticket uuid or key to make this ticket a subtask of, or null to detach it. One level only: the parent must be live and not a subtask, and a ticket with subtasks cannot become one.
    #[serde(default, deserialize_with = "double_option")]
    pub parent: Option<Option<String>>,
    /// Project id or name, or null to clear. An archived project refuses new tickets.
    #[serde(default, deserialize_with = "double_option")]
    pub project: Option<Option<String>>,
    /// Release id or name, or null to clear.
    #[serde(default, deserialize_with = "double_option")]
    pub release: Option<Option<String>>,
    /// The `updated_at` of the ticket as you read it. When one of the fields you write was changed after it, the call
    /// is refused with EDIT_CONFLICT and changes nothing. Pass it when you rewrite a title or a description.
    #[serde(default)]
    pub if_unchanged_since: Option<String>,
    /// Replaces the milestones the ticket is in (id or name); `[]` takes it out of all. Prefer add_milestones / remove_milestones: they edit the ones it has when the write runs.
    #[serde(default)]
    pub milestones: Option<Vec<String>>,
    /// Milestones to put the ticket in (id or name), all of its project: one of another project is refused, and a ticket without a project gets the milestone's.
    #[serde(default)]
    pub add_milestones: Option<Vec<String>>,
    /// Milestones to take the ticket out of (id or name).
    #[serde(default)]
    pub remove_milestones: Option<Vec<String>>,
    /// Put the ticket's live subtasks in the same milestones: the ones this call names, or all of the ticket's. A subtask counts only in the milestones it is in itself.
    #[serde(default)]
    pub add_subtasks: bool,
    /// The day it should be done, `YYYY-MM-DD`, or null to clear it.
    #[serde(default, deserialize_with = "double_option")]
    pub due_at: Option<Option<String>>,
    /// Replaces the whole list of what done means. An entry with the same words as one there keeps whether it is met and its proof; with other words, whatever its id, it is a new one, not met.
    #[serde(default)]
    pub criteria: Option<Vec<CriterionInput>>,
    /// Replaces the tickets it comes after (uuid or key), at most 10, of any project; `[]` empties the list. Prefer add_after / remove_after: they edit the ones it has when the write runs. Refused when one of them already comes after this ticket. It only informs: nothing is held back.
    #[serde(default)]
    pub after: Option<Vec<String>>,
    /// Tickets (uuid or key) to put at the end of the ones it comes after, refused as `after` refuses them; one already there is skipped. Applied after `after` and `remove_after`.
    #[serde(default)]
    pub add_after: Option<Vec<String>>,
    /// Tickets (uuid or key) it comes after no more, deleted ones too; one that isn't in the list is skipped, one that names no ticket is refused. Applied after `after`, before `add_after`.
    #[serde(default)]
    pub remove_after: Option<Vec<String>>,
    #[serde(default)]
    pub actor: Option<String>,
    /// Return the compact row (id, key, title, status, priority, assignee, comment_count, open_questions) instead of the full ticket.
    #[serde(default)]
    pub compact: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TicketClaimInput {
    /// Ticket uuid or human-readable key (KAN-1, case-insensitive).
    pub id: String,
    /// Who takes it: your agent profile id. Defaults to `user`. Becomes the assignee.
    #[serde(default)]
    pub actor: Option<String>,
    /// Column id to move it to. Default: `in_progress`, unless the ticket is there or further.
    #[serde(default)]
    pub status: Option<String>,
    /// Take it from whoever claimed it. Only when you know that their work has stopped, or a person said so.
    #[serde(default)]
    pub take_over: bool,
    /// Return the compact row (id, key, title, status, priority, assignee, comment_count, open_questions) instead of the full ticket.
    #[serde(default)]
    pub compact: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TicketMoveInput {
    /// Ticket uuid or human-readable key (KAN-1, case-insensitive).
    pub id: String,
    /// Target column id.
    pub status: String,
    /// Zero-based position in the target column.
    #[serde(default)]
    pub index: Option<u64>,
    #[serde(default)]
    pub actor: Option<String>,
    /// Return the compact row (id, key, title, status, priority, assignee, comment_count, open_questions) instead of the full ticket.
    #[serde(default)]
    pub compact: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TicketRefInput {
    /// Ticket uuid or human-readable key (KAN-1, case-insensitive).
    pub id: String,
    #[serde(default)]
    pub actor: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommentCreateInput {
    /// Ticket uuid or human-readable key (KAN-1, case-insensitive).
    pub ticket_id: String,
    /// Comment body. Markdown is rendered in the console.
    pub body: String,
    /// Comment id to reply to; replies stay one level deep.
    #[serde(default)]
    pub parent_id: Option<String>,
    /// Agent profile id, or `user`. Defaults to `user`.
    #[serde(default)]
    pub author: Option<String>,
    /// Return the ticket as its compact row (id, key, title, status, priority, assignee, comment_count, open_questions) instead of the full ticket.
    #[serde(default)]
    pub compact: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommentListInput {
    /// Ticket uuid or human-readable key (KAN-1, case-insensitive).
    pub ticket_id: String,
    /// Only comments by exactly this author.
    #[serde(default)]
    pub author: Option<String>,
    /// Skip comments by this author — e.g. your own. On a team board a teammate's agent with the same profile is
    /// another author.
    #[serde(default)]
    pub exclude_author: Option<String>,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub root_only: bool,
    /// ISO timestamp; only comments created after it.
    #[serde(default)]
    pub since: Option<String>,
    #[serde(default)]
    pub include_deleted: bool,
    #[serde(default)]
    pub limit: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ActivityListInput {
    /// Ticket uuid or key. Omit for board-wide activity, newest first.
    #[serde(default)]
    pub ticket_id: Option<String>,
    #[serde(default)]
    pub types: Option<Vec<String>>,
    #[serde(default)]
    pub since: Option<String>,
    #[serde(default)]
    pub limit: Option<u64>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct SessionLinksInput {
    /// One project's tickets (id or name); an empty string: the tickets in no project.
    #[serde(default)]
    pub project_id: Option<String>,
    /// One ticket, by uuid or human-readable key (KAN-1, case-insensitive).
    #[serde(default)]
    pub ticket_id: Option<String>,
    /// One agent session's tickets.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Several sessions' tickets at once (with `session_id`, if given), at most 50: a conversation and its
    /// subagents. Each row names its session. An empty list matches nothing.
    #[serde(default)]
    #[schemars(length(max = 50))]
    pub session_ids: Option<Vec<String>>,
}

/// Most sessions one `kanban::sessions::links` call takes in `session_ids`.
pub const LINKS_MAX_SESSIONS: usize = 50;

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ProjectListInput {
    /// Include archived projects. Default false.
    #[serde(default)]
    pub include_archived: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProjectCreateInput {
    /// Required; unique among projects (ASCII case ignored).
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Agent profile id, or `user`.
    #[serde(default)]
    pub lead: Option<String>,
    /// blue | purple | teal | green | amber | rose.
    #[serde(default)]
    pub color: Option<String>,
    /// GitHub repositories as owner/name; null clears on update.
    #[serde(default)]
    pub repos: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProjectUpdateInput {
    /// Project id or name.
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// Agent profile id, `user`, or null to clear.
    #[serde(default, deserialize_with = "double_option")]
    pub lead: Option<Option<String>>,
    /// blue | purple | teal | green | amber | rose, or null to clear.
    #[serde(default, deserialize_with = "double_option")]
    pub color: Option<Option<String>>,
    /// GitHub repositories as owner/name; null clears on update.
    #[serde(default, deserialize_with = "double_option")]
    pub repos: Option<Option<Vec<String>>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EntityRefInput {
    /// Project or release id, or its name.
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReleaseCreateInput {
    /// Required; unique among releases (ASCII case ignored).
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Target date, `YYYY-MM-DD`.
    #[serde(default)]
    pub target_at: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReleaseUpdateInput {
    /// Release id or name.
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// Target date `YYYY-MM-DD`, or null to clear.
    #[serde(default, deserialize_with = "double_option")]
    pub target_at: Option<Option<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReleaseShipInput {
    /// Release id or name.
    pub id: String,
    /// Where the live tickets that are not done go: another release's id or name, or null to take them out of any release. Required when there are such tickets; the target must exist and not be released.
    #[serde(default, deserialize_with = "double_option")]
    pub move_open_to: Option<Option<String>>,
    /// Who ships it, recorded on the tickets that move. Defaults to `user`.
    #[serde(default)]
    pub actor: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LabelConvertInput {
    /// The label to convert; matched ASCII case-insensitively.
    pub label: String,
    /// Convert into a project, a release or a milestone of a project.
    pub into: ConvertInto,
    /// An existing project, release or milestone (id or name) to add the tickets to.
    #[serde(default)]
    pub id: Option<String>,
    /// Without `id`: the name of the one to create, or to reuse when one has this name.
    #[serde(default)]
    pub name: Option<String>,
    /// Milestones: the project (id or name) it is a step of. Required with `name`.
    #[serde(default)]
    pub project: Option<String>,
    /// Description of what this call creates.
    #[serde(default)]
    pub description: Option<String>,
    /// Target date `YYYY-MM-DD` of a release or milestone created by this call.
    #[serde(default)]
    pub target_at: Option<String>,
    /// Also move tickets that are in another project or release; for a milestone, the ones in another project. Default false: they are kept where they are.
    #[serde(default)]
    pub replace: bool,
    /// Remove the label from the tickets that end up in it. Default false.
    #[serde(default)]
    pub remove_label: bool,
    /// Releases: mark the release released when every live ticket in it is done, dated at the last of them.
    #[serde(default)]
    pub mark_released_if_done: bool,
    /// Who converts it, recorded on the tickets that change. Defaults to `user`.
    #[serde(default)]
    pub actor: Option<String>,
    /// Compute the buckets and change nothing.
    #[serde(default)]
    pub dry_run: bool,
}

/* ── responses ────────────────────────────────────────────────────────── */

#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigInfo {
    /// The worker name, `kanban`: every function id and page id starts with it.
    pub worker: String,
    pub configuration_id: String,
    /// Configured path, as written.
    pub data_path: String,
    /// Absolute folder the board file is read from.
    pub data_path_resolved: String,
    /// Absolute path of board.json.
    pub board_file: String,
    pub project_root: String,
    pub id_prefix: String,
    pub default_status: String,
    /// The column that counts as done for progress, releases and subtasks.
    pub done_status: String,
    /// The column that counts as canceled (out of progress and release totals); null when the board has none.
    pub canceled_status: Option<String>,
    /// Board columns left to right, each with its stage.
    pub columns: Vec<Column>,
    pub priorities: Vec<String>,
    pub agents_path: String,
    pub agents_path_resolved: String,
    /// How many observers `kanban::on-change` and `kanban::on-comment` have.
    pub observers: ObserverCounts,
    /// The team board of this machine; null without one. With `board: "team"` the columns, priorities, statuses
    /// and key prefix above are that board's.
    pub remote: Option<crate::remote::RemoteInfo>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardColumnView {
    pub id: String,
    pub label: String,
    /// What the column means: todo, doing, review, done or canceled.
    pub stage: Stage,
    pub tickets: Vec<TicketRow>,
    /// Tickets in the column that pass the filters, before `offset` and `limit`.
    pub total: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardView {
    /// The columns asked for (all by default), each with the tickets the filters kept.
    pub columns: Vec<BoardColumnView>,
    /// Every live ticket on the board, regardless of the filters above.
    pub ticket_count: u64,
    pub deleted_count: u64,
    pub priorities: Vec<String>,
    pub default_status: String,
    /// The column that counts as done for progress, releases and subtasks.
    pub done_status: String,
    /// The column that counts as canceled (out of progress and release totals); null when the board has none.
    pub canceled_status: Option<String>,
    pub id_prefix: String,
    pub data_path_resolved: String,
    pub board_file: String,
    /// When this read was answered.
    pub updated_at: String,
    /// The newest `updated_at` among the tickets this read holds (deleted ones included), or the Unix epoch on an
    /// empty board. Every write is stamped after the newest one on the board, so a write stamped after `as_of` is
    /// not in this read, even when it was stamped before `updated_at` (the read does not wait for writes in flight).
    pub as_of: String,
    /// Every project, archived ones included, by name.
    pub projects: Vec<ProjectView>,
    /// Every release, by target date (none last) then name.
    pub releases: Vec<ReleaseView>,
    /// The milestones of the projects that are not archived, completed ones too, by project and in their order: their dates, their tickets by stage, and when they land.
    pub milestones: Vec<MilestoneRow>,
    /// Only when `zone` was given: its clock, for a reader that knows no timezones. Each is `[from_ms, minutes]`: from that instant on (epoch ms), clocks are that many minutes ahead of UTC, behind it below 0. The first holds at the oldest instant here (and before it); then one for each change, up to a year after now or after the newest instant here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offsets: Option<Vec<Offset>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TicketList {
    pub tickets: Vec<TicketRow>,
    /// Rows returned.
    pub count: u64,
    /// Tickets that pass the filters, before `offset` and `limit`.
    pub total: u64,
    /// Only when `zone` was given: its clock, for a reader that knows no timezones. Each is `[from_ms, minutes]`: from that instant on (epoch ms), clocks are that many minutes ahead of UTC, behind it below 0. The first holds at the oldest instant here (and before it); then one for each change, up to a year after now or after the newest instant here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offsets: Option<Vec<Offset>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TicketLinks {
    /// Live tickets whose key appears in this ticket's title, description or comments, by ticket number.
    pub mentions: Vec<TicketRow>,
    /// Live tickets whose title, description or comments mention this ticket's key, by ticket number.
    pub mentioned_by: Vec<TicketRow>,
}

/// What a ticket write returns: the full ticket, or its compact row when the
/// request asked for `compact`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum TicketWritten {
    Full(Box<TicketView>),
    Brief(TicketBrief),
}

pub fn written(view: TicketView, compact: bool) -> TicketWritten {
    if compact {
        TicketWritten::Brief(board::brief(&view.ticket))
    } else {
        TicketWritten::Full(Box::new(view))
    }
}

/// What `kanban::ticket::update` returns: the ticket, and what it left behind.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TicketUpdated {
    #[serde(flatten)]
    pub ticket: TicketWritten,
    /// The milestones the ticket left because it changed project; absent when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_milestones: Vec<MilestoneRef>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CommentCreated {
    pub comment: Comment,
    pub ticket: TicketWritten,
}

pub fn comment_created(comment: Comment, ticket: TicketView, compact: bool) -> CommentCreated {
    CommentCreated {
        comment,
        ticket: written(ticket, compact),
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectList {
    pub projects: Vec<ProjectView>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ReleaseList {
    pub releases: Vec<ReleaseView>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ShipResult {
    pub release: ReleaseView,
    /// The tickets that were not done and moved out of the release.
    pub moved: Vec<TicketRow>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Deleted {
    pub deleted: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ConvertResult {
    /// The project, release or milestone after the conversion; with `dry_run`, the existing one or null.
    pub entity: Option<EntityView>,
    pub created: bool,
    /// Ticket keys per outcome, from where the tickets were before the call.
    pub buckets: Buckets,
    /// The tickets that were changed.
    pub tickets: Vec<TicketRow>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CommentList {
    pub comments: Vec<Comment>,
    pub count: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ActivityList {
    pub activity: Vec<Activity>,
    pub count: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SessionLinks {
    pub links: Vec<crate::session_links::SessionLink>,
    pub count: u64,
}

/// What `kanban::ticket::lookup` answers.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct TicketLookup {
    /// The tickets found, in the order their keys were first asked for, each once.
    pub tickets: Vec<LookupTicket>,
    /// The keys, exactly as asked (a blank one too), that name no ticket (or a deleted one without
    /// `include_deleted`): each once, its first spelling, keys equal but for case and surrounding
    /// spaces being one.
    pub missing: Vec<String>,
}

/// One ticket a key names.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LookupTicket {
    /// The canonical key (KAN-1), whatever case was asked.
    pub key: String,
    pub id: String,
    pub title: String,
    /// Column id.
    pub status: String,
    /// The column's name on the board; absent when the status names no configured column.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    /// Agent profile id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    pub created_at: String,
    /// Set for a soft-deleted ticket (only with `include_deleted`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<String>,
}

/* ── plumbing ─────────────────────────────────────────────────────────── */

/// The stamp of the newest write to a ticket or a plan of `board` (compared as instants, like `next_at`; a value that
/// does not parse counts as the oldest), or the Unix epoch on an empty board.
pub fn newest_write(board: &Board) -> String {
    board
        .tickets
        .values()
        .map(|ticket| &ticket.updated_at)
        .chain(board.plans.values().map(|plan| &plan.at))
        .max_by_key(|at| {
            chrono::DateTime::parse_from_rfc3339(at)
                .map(|at| at.timestamp_millis())
                .unwrap_or(i64::MIN)
        })
        .cloned()
        .unwrap_or_else(|| "1970-01-01T00:00:00.000Z".to_string())
}

fn not_found(id: &str) -> Error {
    Error::Handler(format!("ticket not found: {id}"))
}

fn limit(value: Option<u64>) -> Option<usize> {
    value.map(|limit| limit as usize)
}

/// What a mutation hands back to [`apply`]: the function's result and the
/// tickets to announce.
pub struct Outcome<T> {
    pub result: T,
    /// The tickets that changed, announced on `kanban::on-change` one event
    /// each: the first under the call's own event name, any further one (a
    /// parent written by an attach, a ticket moved by a ship) as
    /// `ticket.updated`. Empty announces nothing.
    pub tickets: Vec<TicketView>,
    pub comment: Option<Comment>,
}

impl<T> Outcome<T> {
    /// A mutation that changed no ticket (a project, a release).
    pub fn silent(result: T) -> Self {
        Self {
            result,
            tickets: Vec::new(),
            comment: None,
        }
    }
}

/// The `kanban::on-change` events of one write, one per announced ticket: the
/// first under the call's own `event` name (carrying the comment, if any), any
/// further one (a parent written by an attach, a ticket moved by a ship) as
/// `ticket.updated`. `ticket.progress` carries the ticket's summary only.
/// `at` is the write's timestamp.
pub fn change_events(
    board: &Board,
    event: &str,
    tickets: &[TicketView],
    comment: Option<&Comment>,
    at: &str,
) -> Vec<ChangeEvent> {
    tickets
        .iter()
        .enumerate()
        .map(|(index, view)| ChangeEvent {
            event: if index == 0 { event } else { "ticket.updated" }.to_string(),
            ticket_id: view.ticket.id.clone(),
            ticket_key: view.ticket.key.clone(),
            ticket: match TicketPayload::from(view.clone()) {
                whole if event == PROGRESS_EVENT => whole.summarized(),
                whole => whole,
            },
            comment: comment.filter(|_| index == 0).cloned(),
            activity: view.ticket.activity.last().cloned(),
            at: at.to_string(),
            releases: board::event_releases(board, &view.ticket, at),
            board: None,
            projects: board::event_projects(board, &view.ticket, at),
            parent_key: view.parent.as_ref().map(|parent| parent.key.clone()),
        })
        .collect()
}

/// The refusals a caller tells apart by their code; the rest are sentences.
const CODES: [&str; 3] = [
    milestones::OTHER_PROJECT,
    milestones::PERSON_ONLY,
    limits::PERSON_ONLY,
];

/// The error of a refused call: a message that starts with one of [`CODES`]
/// (`CODE: what happened`) has it for its code on the wire.
pub(crate) fn refused(message: String) -> Error {
    let coded = message
        .split_once(": ")
        .and_then(|(code, rest)| Some((CODES.into_iter().find(|known| *known == code)?, rest)));
    match coded {
        Some((code, rest)) => Error::Remote {
            code: code.to_string(),
            message: rest.to_string(),
            stacktrace: None,
        },
        None => Error::Handler(message),
    }
}

/// Run one mutation under the store lock, then tell whoever listens
/// ([`events::announce`]). The events, what they select observers by, and a
/// `plan.updated` for each project, release or milestone written are built
/// under the lock, and only when somebody does.
pub(crate) async fn apply<T>(
    ctx: &Ctx,
    event: &str,
    run: impl FnOnce(&mut Board, &BoardContext, &str) -> Result<Outcome<T>, Refused>,
) -> Result<Outcome<T>, Error> {
    let listened = events::anyone_listens(ctx);
    let (outcome, events, plans) = ctx
        .store
        .update(|board, config| {
            let at = board::next_at(board, chrono::Utc::now().timestamp_millis());
            let before = board.clone();
            let outcome = run(board, &BoardContext::from(config), &at)?;
            let (events, plans) = if listened {
                let comment = outcome.comment.as_ref();
                (
                    change_events(board, event, &outcome.tickets, comment, &at),
                    plan_events(&before, board, &at),
                )
            } else {
                (Vec::new(), Vec::new())
            };
            Ok((outcome, events, plans))
        })
        .await?;
    for event in &events {
        events::announce(ctx, event).await;
    }
    for event in &plans {
        events::announce_plan(ctx, event).await;
    }
    if crate::dispatch::relevant(
        &config_snapshot(&ctx.config).dispatch,
        outcome.tickets.iter().map(|view| &view.ticket),
    ) {
        ctx.dispatch.poke();
    }
    ctx.working.poke();
    Ok(outcome)
}

/// The views of these tickets on the board as it is now (unknown ids skipped).
pub fn views<'a>(
    board: &Board,
    context: &BoardContext,
    ids: impl IntoIterator<Item = &'a String>,
) -> Vec<TicketView> {
    ids.into_iter()
        .filter_map(|id| view_of(board, id, context))
        .collect()
}

/// The outcome of a mutation of one ticket, plus the tickets it wrote besides
/// (`related`: the old and new parent of an attach, its subtasks). Its own event is called
/// only when the ticket differs from how it was before: a patch, move, delete
/// or restore that changed nothing calls no event function (its activity tail
/// would be stale). The result is the ticket's view on the board after the write.
pub fn ticket_outcome(
    board: &Board,
    context: &BoardContext,
    before: Option<Ticket>,
    after: Option<Ticket>,
    related: &[String],
) -> Outcome<Option<TicketView>> {
    let view = after
        .as_ref()
        .map(|ticket| ticket_view(board, ticket, context));
    // Subtasks may be written while the ticket itself stays as it was.
    let tickets = view
        .iter()
        .filter(|_| before != after)
        .cloned()
        .chain(views(board, context, related))
        .collect();
    Outcome {
        result: view,
        tickets,
        comment: None,
    }
}

/// Now, for an answer about this board: the time in a zone, and who works.
pub(crate) fn moment(
    ctx: &Ctx,
    board: &Board,
    config: &KanbanConfig,
    zone: Option<&str>,
) -> Result<Moment, Error> {
    let person = Person {
        name: members::me(),
        people: ctx.members.roster().people(),
    };
    ctx.working
        .moment(board, &BoardContext::from(config), zone, person)
        .map_err(Error::Handler)
}

async fn read(ctx: &Ctx) -> Result<Board, Error> {
    ctx.store.read().await.map_err(Error::Handler)
}

/* ── handlers ─────────────────────────────────────────────────────────── */

async fn config_info(ctx: Arc<Ctx>, _: Empty) -> Result<ConfigInfo, Error> {
    let config = config_snapshot(&ctx.config);
    Ok(ConfigInfo {
        worker: "kanban".to_string(),
        configuration_id: ctx.config_id.to_string(),
        data_path: config.data_path.clone(),
        data_path_resolved: config.data_path_resolved().display().to_string(),
        board_file: config.board_file().display().to_string(),
        project_root: crate::config::project_root().display().to_string(),
        id_prefix: config.id_prefix.clone(),
        default_status: config.default_status.clone(),
        done_status: config.done_status.clone(),
        canceled_status: config.canceled_status.clone(),
        columns: config.staged_columns(),
        priorities: config.priorities.clone(),
        agents_path: config.agents_path.clone(),
        agents_path_resolved: config.agents_path_resolved().display().to_string(),
        observers: observer_counts(&ctx.iii),
        remote: None,
    })
}

/// `kanban::config::info`: this machine's settings and how its team board is
/// doing. With `board: "team"`, the server's board, and what stays here (the
/// settings entry, the agents folder, the observers).
async fn config_info_here(
    ctx: Arc<Ctx>,
    request: Request<Empty>,
) -> Result<Reply<ConfigInfo>, Error> {
    let place = route::place(&ctx, "kanban::config::info", &request.raw).await?;
    let mut here = config_info(ctx.clone(), request.typed).await?;
    here.remote = ctx.remote.link().map(|link| link.info());
    let Place::Team(link, payload) = place else {
        return Ok(Reply::Here(here));
    };
    let mut there = link.call("kanban::config::info", payload).await?;
    let here = serde_json::to_value(here).map_err(|error| Error::Serde(error.to_string()))?;
    for field in [
        "configuration_id",
        // Where the files of the server are is its own business.
        "data_path",
        "data_path_resolved",
        "board_file",
        "project_root",
        "agents_path",
        "agents_path_resolved",
        "observers",
        "remote",
    ] {
        there[field] = here[field].clone();
    }
    route::mark("kanban::config::info", &mut there);
    Ok(Reply::There(there))
}

/// The board projection `kanban::board::get` returns — pure, so the filters
/// are testable without an engine.
pub fn board_view(
    board: &Board,
    config: &KanbanConfig,
    input: &BoardGetInput,
    moment: &Moment,
) -> BoardView {
    let wanted: Vec<&str> = input
        .statuses
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|status| status.trim())
        .filter(|status| !status.is_empty())
        .collect();
    // Every matching ticket of a column: its count is the column's total, then the page is cut.
    let filter = |status: Option<String>| TicketFilter {
        status,
        include_deleted: input.include_deleted,
        updated_since: input.updated_since.clone(),
        parent_id: input.parent_id.clone(),
        project_id: input.project_id.clone(),
        release_id: input.release_id.clone(),
        ..TicketFilter::default()
    };
    let context = BoardContext::from(config);
    let stages = context.stages();
    let mut view = BoardView {
        columns: config
            .columns
            .iter()
            .filter(|column| wanted.is_empty() || wanted.contains(&column.id.as_str()))
            .map(|column| {
                let matching = board::list_tickets(board, &filter(Some(column.id.clone())));
                let total = matching.len() as u64;
                BoardColumnView {
                    id: column.id.clone(),
                    label: column.label.clone(),
                    stage: stages.of(&column.id),
                    tickets: board::page(matching, limit(input.offset), limit(input.limit))
                        .into_iter()
                        .map(|ticket| row_at(board, ticket, input.compact, &stages, moment))
                        .collect(),
                    total,
                }
            })
            .collect(),
        ticket_count: board::list_tickets(
            board,
            &TicketFilter {
                include_deleted: input.include_deleted,
                ..TicketFilter::default()
            },
        )
        .len() as u64,
        deleted_count: board
            .tickets
            .values()
            .filter(|ticket| ticket.deleted_at.is_some())
            .count() as u64,
        priorities: config.priorities.clone(),
        default_status: config.default_status.clone(),
        done_status: config.done_status.clone(),
        canceled_status: config.canceled_status.clone(),
        id_prefix: config.id_prefix.clone(),
        data_path_resolved: config.data_path_resolved().display().to_string(),
        board_file: config.board_file().display().to_string(),
        updated_at: moment
            .calendar
            .now
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        as_of: newest_write(board),
        projects: plan::project_views(board, &context, true),
        releases: plan::release_views(board, &context),
        milestones: overview::milestone_rows(board, config, moment),
        offsets: None,
    };
    view.offsets = moment.calendar.offsets(input.zone.as_deref(), &view);
    view
}

async fn board_get(ctx: Arc<Ctx>, input: BoardGetInput) -> Result<BoardView, Error> {
    let config = config_snapshot(&ctx.config);
    let board = read(&ctx).await?;
    let moment = moment(&ctx, &board, &config, input.zone.as_deref())?;
    Ok(board_view(&board, &config, &input, &moment))
}

async fn ticket_create(ctx: Arc<Ctx>, input: TicketCreateInput) -> Result<TicketWritten, Error> {
    let create = CreateTicketInput {
        title: input.title,
        description: input.description,
        status: input.status,
        priority: input.priority,
        assignee: input.assignee,
        labels: input.labels,
        pills: input.pills,
        parent: input.parent,
        project: input.project,
        release: input.release,
        milestones: input.milestones,
        due_at: input.due_at,
        criteria: input.criteria,
        after: input.after,
        actor: input.actor,
    };
    let outcome = apply(&ctx, "ticket.created", |board, context, at| {
        let ticket = board::create_ticket(board, &create, context, at)?;
        // The new ticket first, then the parent it was filed under.
        let ids: Vec<String> = std::iter::once(ticket.id.clone())
            .chain(ticket.parent_id.clone())
            .collect();
        let tickets = views(board, context, &ids);
        Ok(Outcome {
            result: tickets[0].clone(),
            tickets,
            comment: None,
        })
    })
    .await?;
    Ok(written(outcome.result, input.compact))
}

/// `kanban::ticket::get` answers: the ticket view with its activity bounded,
/// so a long-lived ticket stays under the caller's result-size cap.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TicketGetView {
    #[serde(flatten)]
    pub view: TicketView,
    /// Activity entries the ticket has in total; `activity` holds fewer when
    /// older non-comment entries were left out (`kanban::activity::list` pages them all).
    pub activity_total: u64,
    /// The agent session at work on it now; null when none is.
    pub working: Option<AtWork>,
    /// The tickets that come after this one, by number, at most 50.
    pub waited_by: Vec<Tied>,
    /// How many there are, only when `waited_by` has not all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waited_by_total: Option<u64>,
}

/// Non-comment activity entries `kanban::ticket::get` returns (the newest).
pub const GET_ACTIVITY_MAX: usize = 50;
/// Characters of a changed text value kept in `kanban::ticket::get` activity.
pub const GET_CHANGE_TEXT_MAX: usize = 200;

/// Bound the activity of a `ticket::get` response only: keep every
/// `comment.created` entry (the discussion) plus the newest
/// [`GET_ACTIVITY_MAX`] others, and cut each string in `changes[].from/to`
/// longer than [`GET_CHANGE_TEXT_MAX`] chars to a prefix plus a marker with the
/// original length. Storage, `activity::list` and events keep the full text.
pub fn bound_for_get(mut view: TicketView) -> TicketGetView {
    let activity = &mut view.ticket.activity;
    let activity_total = activity.len() as u64;
    activity.sort_by_key(|entry| entry.seq);
    let others = activity
        .iter()
        .filter(|entry| entry.kind != "comment.created")
        .count();
    let mut skip = others.saturating_sub(GET_ACTIVITY_MAX);
    activity.retain(|entry| {
        if entry.kind == "comment.created" || skip == 0 {
            return true;
        }
        skip -= 1;
        false
    });
    for change in activity
        .iter_mut()
        .filter_map(|entry| entry.changes.as_mut())
        .flatten()
    {
        for value in [&mut change.from, &mut change.to] {
            if let Value::String(text) = value {
                let chars = text.chars().count();
                if chars > GET_CHANGE_TEXT_MAX {
                    let prefix: String = text.chars().take(GET_CHANGE_TEXT_MAX).collect();
                    *text = format!(
                        "{prefix}… [truncated, {chars} chars; kanban::activity::list has the full text]"
                    );
                }
            }
        }
    }
    TicketGetView {
        view,
        activity_total,
        working: None,
        waited_by: Vec::new(),
        waited_by_total: None,
    }
}

/// What `kanban::ticket::get` answers: pure, so it is testable without an engine.
pub fn ticket_get_view(
    board: &Board,
    ticket: &Ticket,
    config: &KanbanConfig,
    moment: &Moment,
) -> TicketGetView {
    let context = BoardContext::from(config);
    let (waited_by, total) = after::waited_by(board, ticket, &context.stages());
    TicketGetView {
        working: moment.on(&ticket.id).map(AtWork::from),
        waited_by_total: (total > waited_by.len()).then_some(total as u64),
        waited_by,
        ..bound_for_get(ticket_view(board, ticket, &context))
    }
}

async fn ticket_get(ctx: Arc<Ctx>, input: TicketGetInput) -> Result<TicketGetView, Error> {
    let config = config_snapshot(&ctx.config);
    let board = read(&ctx).await?;
    let ticket = board::find_ticket(&board, &input.id).ok_or_else(|| not_found(&input.id))?;
    let moment = moment(&ctx, &board, &config, None)?;
    Ok(ticket_get_view(&board, ticket, &config, &moment))
}

/// Why `kanban::ticket::lookup` refuses `input` (`invalid_request`): no keys, or more than
/// [`LOOKUP_MAX_KEYS`].
fn check_lookup(input: &TicketLookupInput) -> Result<(), String> {
    if input.keys.is_empty() || input.keys.len() > LOOKUP_MAX_KEYS {
        return Err(format!(
            "keys: between 1 and {LOOKUP_MAX_KEYS} keys per call, got {}",
            input.keys.len()
        ));
    }
    Ok(())
}

/// What `kanban::ticket::lookup` answers — pure, so it is testable without an engine. `Err` is the
/// `invalid_request` message.
pub fn ticket_lookup_view(
    board: &Board,
    config: &KanbanConfig,
    input: &TicketLookupInput,
) -> Result<TicketLookup, String> {
    check_lookup(input)?;
    let by_key: std::collections::HashMap<String, &Ticket> = board
        .tickets
        .values()
        .rev()
        .map(|ticket| (ticket.key.to_lowercase(), ticket))
        .collect();
    let mut seen = std::collections::HashSet::new();
    let mut missed = std::collections::HashSet::new();
    let mut lookup = TicketLookup {
        tickets: Vec::new(),
        missing: Vec::new(),
    };
    for asked in &input.keys {
        let key = asked.trim();
        let found = by_key
            .get(&key.to_lowercase())
            .copied()
            .or_else(|| board.tickets.get(key))
            .filter(|ticket| input.include_deleted || ticket.deleted_at.is_none());
        match found {
            Some(ticket) => {
                if seen.insert(ticket.id.as_str()) {
                    lookup.tickets.push(LookupTicket {
                        key: ticket.key.clone(),
                        id: ticket.id.clone(),
                        title: ticket.title.clone(),
                        status: ticket.status.clone(),
                        status_label: config
                            .columns
                            .iter()
                            .find(|column| column.id == ticket.status)
                            .map(|column| column.label.clone()),
                        priority: Some(ticket.priority.clone()).filter(|p| !p.is_empty()),
                        assignee: ticket.assignee.clone().filter(|a| !a.is_empty()),
                        created_at: ticket.created_at.clone(),
                        deleted_at: ticket.deleted_at.clone(),
                    });
                }
            }
            None => {
                if missed.insert(key.to_lowercase()) {
                    lookup.missing.push(asked.clone());
                }
            }
        }
    }
    Ok(lookup)
}

async fn ticket_lookup(ctx: Arc<Ctx>, input: TicketLookupInput) -> Result<TicketLookup, Error> {
    check_lookup(&input).map_err(invalid_request)?;
    let config = config_snapshot(&ctx.config);
    let board = read(&ctx).await?;
    ticket_lookup_view(&board, &config, &input).map_err(invalid_request)
}

/// A request the function refuses as malformed: code `invalid_request` on the wire.
pub(crate) fn invalid_request(message: String) -> Error {
    Error::Remote {
        code: "invalid_request".to_string(),
        message,
        stacktrace: None,
    }
}

/// What `kanban::ticket::list` returns — pure, so it is testable without an engine.
pub fn ticket_list_view(
    board: &Board,
    config: &KanbanConfig,
    input: &TicketListInput,
    moment: &Moment,
) -> Result<TicketList, String> {
    let milestone_id = match input.milestone_id.as_deref().map(str::trim) {
        None => None,
        Some("") => Some(String::new()),
        Some(reference) => {
            let project = input.project_id.as_deref();
            Some(milestones::named(board, reference, project)?.id.clone())
        }
    };
    let filter = TicketFilter {
        status: input.status.clone(),
        assignee: input.assignee.clone(),
        include_deleted: input.include_deleted,
        updated_since: input.updated_since.clone(),
        parent_id: input.parent_id.clone(),
        project_id: input.project_id.clone(),
        release_id: input.release_id.clone(),
        milestone_id,
        ..TicketFilter::default()
    };
    let context = BoardContext::from(config);
    let stages = context.stages();
    let today = moment.calendar.today();
    let one_of = |wanted: &Option<Vec<String>>, value: &str| match wanted {
        None => true,
        Some(wanted) => wanted.iter().any(|wanted| wanted.trim() == value),
    };
    let busy: HashSet<&str> = moment
        .workers
        .iter()
        .map(|worker| worker.ticket_id.as_str())
        .collect();
    let need = |ticket: &Ticket| {
        let busy = busy.contains(ticket.id.as_str());
        need(ticket, &moment.person, &stages, busy, today)
    };
    let mut matching = board::list_tickets(board, &filter);
    matching.retain(|ticket| {
        one_of(&input.statuses, &ticket.status)
            && one_of(
                &input.assignees,
                ticket.assignee.as_deref().unwrap_or_default().trim(),
            )
            && input
                .stages
                .as_ref()
                .is_none_or(|wanted| wanted.contains(&stages.of(&ticket.status)))
            && (!input.needs_you || need(ticket).is_some())
    });
    // Stable sorts: equals stay in board order.
    match input.sort {
        TicketSort::Board => {}
        TicketSort::Updated => matching
            .sort_by_key(|ticket| Reverse(board::changed_at(ticket, board.plans.get(&ticket.id)))),
        TicketSort::Priority => matching.sort_by_key(|ticket| {
            let mut priorities = config.priorities.iter();
            Reverse(priorities.position(|priority| *priority == ticket.priority))
        }),
        TicketSort::NeedsYou => matching.sort_by_cached_key(|ticket| {
            let stage = stages.of(&ticket.status);
            let rank = match (need(ticket), stage) {
                (Some(need), _) => need as u8,
                _ if stage.is_open() && busy.contains(ticket.id.as_str()) => 3,
                (_, Stage::Review) => 4,
                (_, Stage::Doing) => 5,
                (_, Stage::Todo) => 6,
                (_, Stage::Done) => 7,
                (_, Stage::Canceled) => 8,
            };
            let mut columns = config.columns.iter();
            let column = match rank {
                0..=3 => None,
                _ => columns.position(|column| column.id == ticket.status),
            };
            let done =
                (stage == Stage::Done).then(|| schedule::done_at(ticket, &stages).to_string());
            (rank, Reverse(column), Reverse(done))
        }),
    }
    let total = matching.len() as u64;
    let tickets: Vec<TicketRow> = board::page(matching, limit(input.offset), limit(input.limit))
        .into_iter()
        .map(|ticket| row_at(board, ticket, input.compact, &stages, moment))
        .collect();
    Ok(TicketList {
        count: tickets.len() as u64,
        total,
        offsets: moment.calendar.offsets(input.zone.as_deref(), &tickets),
        tickets,
    })
}

async fn ticket_list(ctx: Arc<Ctx>, input: TicketListInput) -> Result<TicketList, Error> {
    let config = config_snapshot(&ctx.config);
    let board = read(&ctx).await?;
    let moment = moment(&ctx, &board, &config, input.zone.as_deref())?;
    ticket_list_view(&board, &config, &input, &moment).map_err(refused)
}

async fn ticket_links(ctx: Arc<Ctx>, input: TicketLinksInput) -> Result<TicketLinks, Error> {
    let config = config_snapshot(&ctx.config);
    let board = read(&ctx).await?;
    let (mentions, mentioned_by) = board::ticket_links(&board, &input.id, &config.id_prefix)
        .ok_or_else(|| not_found(&input.id))?;
    let stages = config.stages();
    let rows = |tickets: Vec<&Ticket>| -> Vec<TicketRow> {
        tickets
            .into_iter()
            .map(|ticket| row(&board, ticket, false, &stages))
            .collect()
    };
    Ok(TicketLinks {
        mentions: rows(mentions),
        mentioned_by: rows(mentioned_by),
    })
}

async fn ticket_update(ctx: Arc<Ctx>, input: TicketUpdateInput) -> Result<TicketUpdated, Error> {
    let patch = UpdatePatch {
        title: input.title,
        description: input.description,
        priority: input.priority,
        assignee: input.assignee,
        status: input.status,
        labels: input.labels,
        add_labels: input.add_labels,
        remove_labels: input.remove_labels,
        pills: input.pills,
        parent: input.parent,
        project: input.project,
        release: input.release,
        milestones: input.milestones,
        add_milestones: input.add_milestones,
        remove_milestones: input.remove_milestones,
        add_subtasks: input.add_subtasks,
        due_at: input.due_at,
        criteria: input.criteria,
        after: input.after,
        add_after: input.add_after,
        remove_after: input.remove_after,
    };
    let actor = input
        .actor
        .as_deref()
        .map(str::trim)
        .filter(|actor| !actor.is_empty())
        .unwrap_or("user")
        .to_string();
    let outcome = apply(&ctx, "ticket.updated", |board, context, at| {
        let before = board::find_ticket(board, &input.id).cloned();
        if let (Some(ticket), Some(since)) = (&before, &input.if_unchanged_since) {
            board::check_unchanged(ticket, &patch, since)?;
        }
        let updated = board::update_ticket(board, &input.id, &patch, &actor, context, at)?;
        let (related, left) = updated
            .as_ref()
            .map(|result| (result.related.clone(), result.left_milestones.clone()))
            .unwrap_or_default();
        let written = ticket_outcome(
            board,
            context,
            before,
            updated.map(|result| result.ticket),
            &related,
        );
        Ok(Outcome {
            result: written.result.map(|ticket| (ticket, left)),
            tickets: written.tickets,
            comment: None,
        })
    })
    .await?;
    outcome
        .result
        .map(|(ticket, left_milestones)| TicketUpdated {
            ticket: written(ticket, input.compact),
            left_milestones,
        })
        .ok_or_else(|| not_found(&input.id))
}

async fn ticket_claim(ctx: Arc<Ctx>, input: TicketClaimInput) -> Result<TicketWritten, Error> {
    let claim = board::ClaimInput {
        actor: board::actor_or_user(input.actor.as_deref()),
        status: input.status,
        take_over: input.take_over,
    };
    let outcome = apply(&ctx, "ticket.updated", |board, context, at| {
        let before = board::find_ticket(board, &input.id).cloned();
        let claimed = board::claim_ticket(board, &input.id, &claim, context, at)?;
        Ok(ticket_outcome(
            board,
            context,
            before,
            claimed.map(|result| result.ticket),
            &[],
        ))
    })
    .await?;
    outcome
        .result
        .map(|ticket| written(ticket, input.compact))
        .ok_or_else(|| not_found(&input.id))
}

async fn ticket_move(ctx: Arc<Ctx>, input: TicketMoveInput) -> Result<TicketWritten, Error> {
    let outcome = apply(&ctx, "ticket.moved", |board, context, at| {
        let before = board::find_ticket(board, &input.id).cloned();
        let moved = board::move_ticket(
            board,
            &input.id,
            &input.status,
            limit(input.index),
            input.actor.as_deref(),
            context,
            at,
        )?;
        Ok(ticket_outcome(board, context, before, moved, &[]))
    })
    .await?;
    outcome
        .result
        .map(|ticket| written(ticket, input.compact))
        .ok_or_else(|| not_found(&input.id))
}

fn actor_of(input: &TicketRefInput) -> String {
    input
        .actor
        .as_deref()
        .map(str::trim)
        .filter(|actor| !actor.is_empty())
        .unwrap_or("user")
        .to_string()
}

async fn ticket_delete(ctx: Arc<Ctx>, input: TicketRefInput) -> Result<TicketView, Error> {
    let actor = actor_of(&input);
    let outcome = apply(&ctx, "ticket.deleted", |board, context, at| {
        let before = board::find_ticket(board, &input.id).cloned();
        let after = board::delete_ticket(board, &input.id, &actor, at);
        Ok(ticket_outcome(board, context, before, after, &[]))
    })
    .await?;
    outcome.result.ok_or_else(|| not_found(&input.id))
}

async fn ticket_restore(ctx: Arc<Ctx>, input: TicketRefInput) -> Result<TicketView, Error> {
    let actor = actor_of(&input);
    let outcome = apply(&ctx, "ticket.restored", |board, context, at| {
        let before = board::find_ticket(board, &input.id).cloned();
        let restored = board::restore_ticket(board, &input.id, &actor, at);
        let related = restored
            .as_ref()
            .map(|result| result.related.clone())
            .unwrap_or_default();
        Ok(ticket_outcome(
            board,
            context,
            before,
            restored.map(|result| result.ticket),
            &related,
        ))
    })
    .await?;
    outcome.result.ok_or_else(|| not_found(&input.id))
}

pub(crate) async fn comment_create(
    ctx: Arc<Ctx>,
    input: CommentCreateInput,
) -> Result<CommentCreated, Error> {
    let compact = input.compact;
    let create = CreateCommentInput {
        ticket_id: input.ticket_id.clone(),
        body: input.body,
        parent_id: input.parent_id,
        author: input.author,
    };
    let outcome = apply(&ctx, "comment.created", |board, context, at| {
        Ok(match board::create_comment(board, &create, at)? {
            Some(result) => {
                let view = ticket_view(board, &result.ticket, context);
                Outcome {
                    result: Some(comment_created(
                        result.comment.clone(),
                        view.clone(),
                        compact,
                    )),
                    tickets: vec![view],
                    comment: Some(result.comment),
                }
            }
            None => Outcome::silent(None),
        })
    })
    .await?;
    outcome.result.ok_or_else(|| not_found(&input.ticket_id))
}

async fn comment_list(ctx: Arc<Ctx>, input: CommentListInput) -> Result<CommentList, Error> {
    let board = read(&ctx).await?;
    let comments = board::list_comments(
        &board,
        &CommentFilter {
            ticket_id: input.ticket_id,
            author: input.author,
            exclude_author: input.exclude_author,
            parent_id: input.parent_id,
            root_only: input.root_only,
            since: input.since,
            include_deleted: input.include_deleted,
            limit: limit(input.limit),
        },
    );
    Ok(CommentList {
        count: comments.len() as u64,
        comments,
    })
}

async fn activity_list(ctx: Arc<Ctx>, input: ActivityListInput) -> Result<ActivityList, Error> {
    let board = read(&ctx).await?;
    let activity = board::list_activity(
        &board,
        &ActivityFilter {
            ticket_id: input.ticket_id,
            types: input.types,
            since: input.since,
            limit: limit(input.limit),
        },
    );
    Ok(ActivityList {
        count: activity.len() as u64,
        activity,
    })
}

async fn sessions_links(ctx: Arc<Ctx>, input: SessionLinksInput) -> Result<SessionLinks, Error> {
    if let Some(ids) = &input.session_ids
        && ids.len() > LINKS_MAX_SESSIONS
    {
        return Err(invalid_request(format!(
            "session_ids: at most {LINKS_MAX_SESSIONS} sessions per call, got {}",
            ids.len()
        )));
    }
    let board = read(&ctx).await?;
    // A ticket or project that names nothing on the board matches nothing, rather than everything.
    let ticket_id = input
        .ticket_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(|id| board::resolve_id(&board, id).unwrap_or_default());
    let project_id = match input.project_id.as_deref().map(str::trim) {
        Some("") => Some(String::new()),
        Some(reference) => Some(
            board::find_project(&board, reference)
                .map(|project| project.id.clone())
                .unwrap_or_else(|| "\u{0}unknown".to_string()),
        ),
        None => None,
    };
    let links = crate::session_links::links(
        &board,
        &crate::session_links::LinksFilter {
            project_id,
            ticket_id,
            ..Default::default()
        }
        .with_sessions(input.session_id, input.session_ids),
    );
    Ok(SessionLinks {
        count: links.len() as u64,
        links,
    })
}

async fn agent_list(ctx: Arc<Ctx>, _: Empty) -> Result<AgentList, Error> {
    let dir = config_snapshot(&ctx.config).agents_path_resolved();
    Ok(agents::list_agents(&ctx.iii, &dir).await)
}

async fn project_list(ctx: Arc<Ctx>, input: ProjectListInput) -> Result<ProjectList, Error> {
    let context = BoardContext::from(&config_snapshot(&ctx.config));
    let board = read(&ctx).await?;
    Ok(ProjectList {
        projects: plan::project_views(&board, &context, input.include_archived),
    })
}

async fn project_create(ctx: Arc<Ctx>, input: ProjectCreateInput) -> Result<ProjectView, Error> {
    let fields = ProjectFields {
        name: Some(input.name),
        description: input.description,
        lead: input.lead.map(Some),
        color: input.color.map(Some),
        repos: input.repos.map(Some),
    };
    let outcome = apply(&ctx, "ticket.updated", |board, context, at| {
        Ok(Outcome::silent(plan::create_project(
            board, &fields, context, at,
        )?))
    })
    .await?;
    Ok(outcome.result)
}

async fn project_update(ctx: Arc<Ctx>, input: ProjectUpdateInput) -> Result<ProjectView, Error> {
    let fields = ProjectFields {
        name: input.name,
        description: input.description,
        lead: input.lead,
        color: input.color,
        repos: input.repos,
    };
    let outcome = apply(&ctx, "ticket.updated", |board, context, at| {
        Ok(Outcome::silent(plan::update_project(
            board, &input.id, &fields, context, at,
        )?))
    })
    .await?;
    Ok(outcome.result)
}

async fn set_project_archived(
    ctx: Arc<Ctx>,
    input: EntityRefInput,
    archived: bool,
) -> Result<ProjectView, Error> {
    let outcome = apply(&ctx, "ticket.updated", |board, context, at| {
        Ok(Outcome::silent(plan::set_project_archived(
            board, &input.id, archived, context, at,
        )?))
    })
    .await?;
    Ok(outcome.result)
}

async fn project_archive(ctx: Arc<Ctx>, input: EntityRefInput) -> Result<ProjectView, Error> {
    set_project_archived(ctx, input, true).await
}

async fn project_restore(ctx: Arc<Ctx>, input: EntityRefInput) -> Result<ProjectView, Error> {
    set_project_archived(ctx, input, false).await
}

async fn release_list(ctx: Arc<Ctx>, _: Empty) -> Result<ReleaseList, Error> {
    let context = BoardContext::from(&config_snapshot(&ctx.config));
    let board = read(&ctx).await?;
    Ok(ReleaseList {
        releases: plan::release_views(&board, &context),
    })
}

async fn release_create(ctx: Arc<Ctx>, input: ReleaseCreateInput) -> Result<ReleaseView, Error> {
    let fields = ReleaseFields {
        name: Some(input.name),
        description: input.description,
        target_at: input.target_at.map(Some),
    };
    let outcome = apply(&ctx, "ticket.updated", |board, context, at| {
        Ok(Outcome::silent(plan::create_release(
            board, &fields, context, at,
        )?))
    })
    .await?;
    Ok(outcome.result)
}

async fn release_update(ctx: Arc<Ctx>, input: ReleaseUpdateInput) -> Result<ReleaseView, Error> {
    let fields = ReleaseFields {
        name: input.name,
        description: input.description,
        target_at: input.target_at,
    };
    let outcome = apply(&ctx, "ticket.updated", |board, context, at| {
        Ok(Outcome::silent(plan::update_release(
            board, &input.id, &fields, context, at,
        )?))
    })
    .await?;
    Ok(outcome.result)
}

async fn release_ship(ctx: Arc<Ctx>, input: ReleaseShipInput) -> Result<ShipResult, Error> {
    let outcome = apply(&ctx, "ticket.updated", |board, context, at| {
        let (release, moved) = plan::ship_release(
            board,
            &input.id,
            input.move_open_to.clone(),
            input.actor.as_deref(),
            context,
            at,
        )?;
        let stages = context.stages();
        Ok(Outcome {
            result: ShipResult {
                release,
                moved: moved
                    .iter()
                    .map(|id| row(board, &board.tickets[id], false, &stages))
                    .collect(),
            },
            tickets: views(board, context, &moved),
            comment: None,
        })
    })
    .await?;
    Ok(outcome.result)
}

async fn release_reopen(ctx: Arc<Ctx>, input: EntityRefInput) -> Result<ReleaseView, Error> {
    let outcome = apply(&ctx, "ticket.updated", |board, context, at| {
        Ok(Outcome::silent(plan::reopen_release(
            board, &input.id, context, at,
        )?))
    })
    .await?;
    Ok(outcome.result)
}

async fn release_delete(ctx: Arc<Ctx>, input: EntityRefInput) -> Result<Deleted, Error> {
    let outcome = apply(&ctx, "ticket.updated", |board, _, _| {
        plan::delete_release(board, &input.id)?;
        Ok(Outcome::silent(Deleted { deleted: true }))
    })
    .await?;
    Ok(outcome.result)
}

async fn label_convert(ctx: Arc<Ctx>, input: LabelConvertInput) -> Result<ConvertResult, Error> {
    let convert = ConvertInput {
        label: input.label,
        into: input.into,
        id: input.id,
        name: input.name,
        project: input.project,
        description: input.description,
        target_at: input.target_at,
        replace: input.replace,
        remove_label: input.remove_label,
        mark_released_if_done: input.mark_released_if_done,
        actor: input.actor,
    };
    if input.dry_run {
        // Read-only: the board file is not rewritten.
        let context = BoardContext::from(&config_snapshot(&ctx.config));
        let board = read(&ctx).await?;
        let plan = plan::plan_convert(&board, &convert).map_err(Error::Handler)?;
        return Ok(ConvertResult {
            entity: plan
                .existing()
                .and_then(|id| plan::entity_view(&board, convert.into, id, &context)),
            created: false,
            buckets: plan.buckets(&board),
            tickets: Vec::new(),
        });
    }
    let outcome = apply(&ctx, "ticket.updated", |board, context, at| {
        let planned = plan::plan_convert(board, &convert)?;
        let buckets = planned.buckets(board);
        let converted = plan::apply_convert(board, &planned, &convert, context, at);
        let stages = context.stages();
        Ok(Outcome {
            tickets: views(board, context, &converted.changed),
            result: ConvertResult {
                entity: Some(converted.entity),
                created: converted.created,
                buckets,
                tickets: converted
                    .changed
                    .iter()
                    .map(|id| row(board, &board.tickets[id], false, &stages))
                    .collect(),
            },
            comment: None,
        })
    })
    .await?;
    Ok(outcome.result)
}

async fn mention_search(
    ctx: Arc<Ctx>,
    input: MentionSearchRequest,
) -> Result<MentionSearchResponse, Error> {
    let board = read(&ctx).await?;
    let config = config_snapshot(&ctx.config);
    Ok(MentionSearchResponse {
        items: mentions::search(&board, &config, &input),
    })
}

async fn mention_get(
    ctx: Arc<Ctx>,
    input: MentionGetRequest,
) -> Result<Option<MentionView>, Error> {
    let board = read(&ctx).await?;
    let config = config_snapshot(&ctx.config);
    Ok(board::find_ticket(&board, &input.id).map(|ticket| mentions::view(&board, ticket, &config)))
}

async fn mention_project_search(
    ctx: Arc<Ctx>,
    input: MentionSearchRequest,
) -> Result<MentionSearchResponse, Error> {
    let context = BoardContext::from(&config_snapshot(&ctx.config));
    let board = read(&ctx).await?;
    Ok(MentionSearchResponse {
        items: mentions::search_projects(&board, &context, &input),
    })
}

async fn mention_project_get(
    ctx: Arc<Ctx>,
    input: MentionGetRequest,
) -> Result<Option<MentionView>, Error> {
    let context = BoardContext::from(&config_snapshot(&ctx.config));
    let board = read(&ctx).await?;
    Ok(mentions::project_view(&board, &context, &input.id))
}

async fn mention_milestone_search(
    ctx: Arc<Ctx>,
    input: MentionSearchRequest,
) -> Result<MentionSearchResponse, Error> {
    let board = read(&ctx).await?;
    Ok(MentionSearchResponse {
        items: mentions::search_milestones(&board, &input),
    })
}

async fn mention_milestone_get(
    ctx: Arc<Ctx>,
    input: MentionGetRequest,
) -> Result<Option<MentionView>, Error> {
    let context = BoardContext::from(&config_snapshot(&ctx.config));
    let board = read(&ctx).await?;
    Ok(mentions::milestone_view(&board, &context, &input.id))
}

/* ── registration ─────────────────────────────────────────────────────── */

/// A request as this worker reads it, and as it came: the server of a team
/// board gets the caller's own payload, with whatever a newer one knows in it.
pub(crate) struct Request<I> {
    pub typed: I,
    pub raw: Value,
}

impl<'de, I: DeserializeOwned> Deserialize<'de> for Request<I> {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        let raw = Value::deserialize(de)?;
        let typed = serde_json::from_value(raw.clone()).map_err(serde::de::Error::custom)?;
        Ok(Self { typed, raw })
    }
}

/// Published as the request itself, with the `board` every such function
/// takes ([`route::place`]).
impl<I: JsonSchema> JsonSchema for Request<I> {
    fn schema_name() -> String {
        I::schema_name()
    }

    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        let schema = I::json_schema(generator);
        let schemars::schema::Schema::Object(mut request) = schema else {
            return schema;
        };
        let mut board = Option::<Which>::json_schema(generator).into_object();
        board.metadata().description = Some(
            "Which board: `local` is this machine's, `team` its team's. Omit it and the ticket, project or release named here decides; a call that names none is about the local board, or both for a list that says so."
                .into(),
        );
        request
            .object()
            .properties
            .insert(BOARD_KEY.into(), board.into());
        request.into()
    }
}

/// An answer computed here, or one with the server's part in it.
#[derive(Serialize)]
#[serde(untagged)]
enum Reply<O> {
    Here(O),
    There(Value),
}

/// Published as the answer itself: the server's has the same shape.
impl<O: JsonSchema> JsonSchema for Reply<O> {
    fn schema_name() -> String {
        O::schema_name()
    }

    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        O::json_schema(generator)
    }
}

/// A function of a board: it runs where the board it is about is, and the
/// machines of the team reach the one here through the door.
fn register<I, O, F, Fut>(ctx: &Arc<Ctx>, id: &'static str, description: &'static str, handler: F)
where
    I: DeserializeOwned + JsonSchema + Send + 'static,
    O: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Ctx>, I) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<O, Error>> + Send + 'static,
{
    register_with(ctx, id, description, None, handler);
}

/// [`register`] for a function people see by a name of its own: its `title`.
fn register_titled<I, O, F, Fut>(
    ctx: &Arc<Ctx>,
    id: &'static str,
    title: &'static str,
    description: &'static str,
    handler: F,
) where
    I: DeserializeOwned + JsonSchema + Send + 'static,
    O: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Ctx>, I) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<O, Error>> + Send + 'static,
{
    let metadata = serde_json::json!({ "title": title });
    register_with(ctx, id, description, Some(metadata), handler);
}

fn register_with<I, O, F, Fut>(
    ctx: &Arc<Ctx>,
    id: &'static str,
    description: &'static str,
    metadata: Option<Value>,
    handler: F,
) where
    I: DeserializeOwned + JsonSchema + Send + 'static,
    O: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Ctx>, I) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<O, Error>> + Send + 'static,
{
    let handler = Arc::new(handler);
    let shared = handler.clone();
    register_door(ctx, id, move |ctx, input| shared(ctx, input));
    register_here(
        ctx,
        id,
        description,
        metadata,
        move |ctx, request: Request<I>| {
            let handler = handler.clone();
            async move {
                match route::place(&ctx, id, &request.raw).await? {
                    Place::Here => handler(ctx, request.typed).await.map(Reply::Here),
                    Place::Team(link, payload) => there(&link, id, payload).await,
                    Place::Both(link, payload) => {
                        let here = to_value(handler(ctx.clone(), request.typed).await?)?;
                        route::with_team(&ctx, &link, id, payload, here)
                            .await
                            .map(Reply::There)
                    }
                }
            }
        },
    );
}

async fn there<O>(link: &Link, id: &str, payload: Value) -> Result<Reply<O>, Error> {
    let mut answer = link.call(id, payload).await?;
    route::mark(id, &mut answer);
    Ok(Reply::There(answer))
}

fn to_value(value: impl Serialize) -> Result<Value, Error> {
    serde_json::to_value(value).map_err(|error| Error::Serde(error.to_string()))
}

/// What a machine of the team can run on the board here, and nothing else.
fn register_door<I, O, F, Fut>(ctx: &Arc<Ctx>, id: &'static str, handler: F)
where
    I: DeserializeOwned + Send + 'static,
    O: Serialize + Send + 'static,
    F: Fn(Arc<Ctx>, I) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<O, Error>> + Send + 'static,
{
    let handler = Arc::new(handler);
    let door: Handler = Box::new(move |ctx, payload| {
        let handler = handler.clone();
        Box::pin(async move {
            let input = serde_json::from_value(payload)
                .map_err(|error| invalid_request(error.to_string()))?;
            to_value(handler(ctx, input).await?)
        })
    });
    let mut doors = ctx.doors.write().unwrap_or_else(|p| p.into_inner());
    doors.insert(id, Arc::new(door));
}

/// A function of this machine, team board or not.
fn register_here<I, O, F, Fut>(
    ctx: &Arc<Ctx>,
    id: &'static str,
    description: &'static str,
    metadata: Option<Value>,
    handler: F,
) where
    I: DeserializeOwned + JsonSchema + Send + 'static,
    O: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Ctx>, I) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<O, Error>> + Send + 'static,
{
    let captured = ctx.clone();
    let mut function = RegisterFunction::new_async(move |input: I| {
        let refused = PERSONS.contains(&id) && crate::session_links::by_agent();
        let answer = (!refused).then(|| handler(captured.clone(), input));
        async move {
            match answer {
                Some(answer) => answer.await,
                None => Err(team::coded(
                    PERSON_ONLY,
                    format!("{id} is for a person to do, in the kanban pages: ask them"),
                )),
            }
        }
    })
    .description(description)
    .observable(!UNOBSERVABLE.contains(&id));
    if let Some(metadata) = described(id, metadata) {
        function = function.metadata(metadata);
    }
    ctx.iii.register_function(id, function);
}

/// What a function says of itself besides its description.
fn described(id: &str, metadata: Option<Value>) -> Option<Value> {
    if !SAYING.contains(&id) {
        return metadata;
    }
    let mut metadata = metadata.unwrap_or_else(|| serde_json::json!({}));
    metadata[session_links::FIELD] = session_links::SAYS.into();
    Some(metadata)
}

/// The answer of a function, on its way.
type Answer<O> = Pin<Box<dyn Future<Output = Result<O, Error>> + Send>>;

/// The handler of a function an agent writes or asks with: it also takes the conversation of an agent outside iii,
/// and [`crate::session_links::caller`] is that one while it runs.
fn said<I, O, F, Fut>(handler: F) -> impl Fn(Arc<Ctx>, Said<I>) -> Answer<O> + Send + Sync + 'static
where
    F: Fn(Arc<Ctx>, I) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<O, Error>> + Send + 'static,
{
    move |ctx, Said { asked, session_id }| {
        let work = handler(ctx, asked);
        Box::pin(async move { session_links::serve(session_id.as_deref(), work).await })
    }
}

/// Registration metadata of the mention search function: console plumbing,
/// hidden from agents and traces like the get function that declares it.
pub fn mention_search_metadata() -> Value {
    json!({ "internal": true, "trace_hidden": true })
}

pub fn register_functions(ctx: &Arc<Ctx>) {
    register_here(
        ctx,
        "kanban::config::info",
        "Resolved kanban settings: the folder the board file lives in, the columns, the numbering prefix, and the team board of this machine, if any (`remote`: its host, your name there, and whether it is connected). With board: \"team\", the columns, statuses, priorities and prefix of that board.",
        None,
        config_info_here,
    );
    register_door(ctx, "kanban::config::info", config_info);
    register_here(
        ctx,
        "kanban::board::rekey",
        "Number the tickets of this machine's board under another prefix (KAN-7 becomes WEB-7), also where other tickets cite them, and new ones from now on. The old keys still find them; the board is backed up first. Refused once machines joined the board as a team's. People only.",
        None,
        team::rekey,
    );
    register(
        ctx,
        "kanban::board::get",
        "Read the board: every configured column with its tickets and their total, the done column, every project and release with its counts, the milestones with their dates, plus the resolved paths and priorities. A row says who works on the ticket now. Narrow it with statuses, updated_since, limit and parent_id / project_id / release_id (empty string = none), page a long column with offset and limit, and ask for compact rows to keep the response small.",
        board_get,
    );
    register_titled(
        ctx,
        "kanban::overview::get",
        "See how the projects are going",
        "Read every project at once: how many tickets are done, its pace (tickets done a week), when it lands with the agents it has now against when it is due (state: done, late, early, on_time, quiet = nothing changed for 5 days, none = nothing to compare, with why), its milestones with the same, how many agents work on it. Also what waits for the person (open questions, tickets ready to look at, their own due soon), who works on what now, what happened last, and tickets done by day. With project (id or name) it is about that one, with the tickets of each milestone and what each comes after. Give zone, the person's timezone, so that days are theirs.",
        overview::overview_get,
    );
    register(
        ctx,
        "kanban::ticket::create",
        "Create a ticket on the board and return it; pass compact to get back only its compact row (id, key, title, status, priority, assignee, comment_count, open_questions). Say what done means in criteria, one line each. Optionally make it a subtask (parent), file it under a project or release (id or name), put it in milestones of its project, give it a due date (due_at, YYYY-MM-DD), or say which tickets it comes after (after): that only informs, nothing is held back.",
        said(ticket_create),
    );
    register(
        ctx,
        "kanban::ticket::get",
        "Read one ticket with its comments and activity, its parent, its live subtasks and their progress, the tickets it comes after (after) and the ones that come after it (waited_by), each with done: true when nobody waits for it any more. The activity is bounded to keep the result small: every comment.created entry plus the newest 50 other entries (activity_total says how many exist), and a changed text longer than 200 chars (a description edit) is cut to a prefix ending in [truncated, N chars; ...]. kanban::activity::list returns the full history and the full text. The id accepts the internal uuid or the human-readable key.",
        ticket_get,
    );
    register(
        ctx,
        "kanban::ticket::lookup",
        "Confirm many ticket keys in one call: keys (1 to 100, KAN-1, case-insensitive) answer the tickets that exist, each once, with the canonical key, id, title, status (column id) and status_label (its name on the board), priority, assignee and created_at, and missing: the keys, exactly as asked (a blank one too), that name no ticket, each once. A soft-deleted ticket is missing unless include_deleted, which answers it with deleted_at. No keys or more than 100 is invalid_request. kanban::ticket::get reads one ticket in full.",
        ticket_lookup,
    );
    register(
        ctx,
        "kanban::ticket::list",
        "List tickets, optionally narrowed to columns (statuses) or what the columns mean (stages), to assignees, an updated_since timestamp, a parent (its subtasks), a project, a release or a milestone (empty string = none), or to what waits for the person (needs_you); sort says the order (board by default, updated, priority, needs_you); offset and limit page the result and total counts every match; compact rows carry only id, key, title, status, priority, assignee, comment_count and open_questions.",
        ticket_list,
    );
    register(
        ctx,
        "kanban::ticket::links",
        "Cross-references of one ticket: the tickets it mentions and the tickets that mention it, found by key (KAN-12) in titles, descriptions and comments. Rows are the same summaries kanban::ticket::list returns. The id accepts the internal uuid or the human-readable key.",
        ticket_links,
    );
    register(
        ctx,
        "kanban::ticket::update",
        "Update a ticket field (title, description, status, priority, assignee, labels, parent, project, release, milestones, after, due_at, criteria) and return the ticket (compact returns only its compact row). To change labels pass add_labels / remove_labels (they edit the current labels, so concurrent edits do not overwrite each other); labels replaces the whole set. parent makes the ticket a subtask (one level: the parent must be live and not a subtask, a ticket with subtasks cannot become one) and null detaches it; the activity is recorded on both tickets. project and release take an id or a name; null clears. add_milestones / remove_milestones put the ticket in milestones of its project; a ticket that changes project leaves the old one's, and left_milestones in the answer lists them. after sets the whole list of tickets this one comes after, and [] empties it; one that already comes after this ticket is refused, and nothing is held back by it; add_after / remove_after edit the ones it has, so concurrent edits do not overwrite each other. criteria sets the whole list of what done means, and kanban::ticket::criterion marks one as met. A patch that changes nothing records and fires nothing. Pass if_unchanged_since (the updated_at you read) when you rewrite a title or a description: EDIT_CONFLICT says that somebody changed it meanwhile, and nothing is written.",
        said(ticket_update),
    );
    register(
        ctx,
        "kanban::ticket::claim",
        "Take a ticket before you work on it: in one write you become its assignee and it moves to in_progress (or status). When somebody else is working on it the call is refused with ALREADY_CLAIMED, which says who, since when and in which session: leave the ticket to them, or pass take_over when that work has stopped. TICKET_CLOSED: it is done, canceled or deleted. The claim ends when the ticket is closed, goes back a column or gets another assignee. Claiming what you hold already changes nothing.",
        said(ticket_claim),
    );
    register(
        ctx,
        "kanban::ticket::move",
        "Move a ticket to a column (and position inside it); used by the board drag and drop. Moving a ticket to where it already is changes nothing; a deleted ticket cannot be moved. Returns the ticket, or only its compact row with compact.",
        said(ticket_move),
    );
    register(
        ctx,
        "kanban::ticket::delete",
        "Soft-delete a ticket: it leaves the board but stays in the board file. Deleting a deleted ticket changes nothing.",
        ticket_delete,
    );
    register(
        ctx,
        "kanban::ticket::restore",
        "Put a soft-deleted ticket back on the board. A subtask whose parent is deleted, gone or a subtask itself comes back detached (activity on both tickets, an event for each), and a ticket it came after that was put after it meanwhile leaves its list. Restoring a ticket that is not deleted changes nothing.",
        ticket_restore,
    );
    register_titled(
        ctx,
        "kanban::ticket::criterion",
        "Mark what is done on a ticket",
        "Say that one of a ticket's criteria (its id, or its words) is met, with the proof: a few words about how you know (\"12 tests pass\") and a link when there is something to open. Mark each one as soon as it is met; when all are, move the ticket to review. met: false takes it back. Returns how the ticket stands, not the whole ticket. The list itself is set with criteria on kanban::ticket::update.",
        said(progress::ticket_criterion),
    );
    register_titled(
        ctx,
        "kanban::ticket::plan",
        "Write the plan of a ticket",
        "Write the plan of the ticket you work on: steps is the whole list, in order, each todo, doing or done; doing says in a few words what you are doing now (\"Running the tests, 61 of 96\") and can be sent alone, as often as it changes. A person follows both live, so write the plan before you start and keep it true. It leaves no line in the ticket's activity. Returns how the ticket stands, with the ids of the steps.",
        said(progress::ticket_plan),
    );
    register(
        ctx,
        "kanban::comment::create",
        "Comment on a ticket, or reply to a comment by passing parent_id. Returns the new comment and the ticket (only its compact row with compact).",
        said(comment_create),
    );
    register(
        ctx,
        "kanban::comment::list",
        "Read a ticket's comments with filtering, with the args a kanban::on-comment observer takes: by author, excluding an author, roots only, or after a timestamp.",
        comment_list,
    );
    register(
        ctx,
        "kanban::activity::list",
        "Read activity narrowed by types, since and limit: one ticket oldest first, or omit ticket_id for the whole board newest first.",
        activity_list,
    );
    register_here(
        ctx,
        "kanban::question::answer",
        "Answer or dismiss a harness question from its ticket; forwards to the harness with by.channel kanban, or records not_delivered when the harness entry is gone. On a team board, a question is answered on the machine of the agent that asked (ASKED_ELSEWHERE says whose). People only.",
        None,
        crate::questions::answer,
    );
    register(
        ctx,
        "kanban::question::list",
        "List mirrored questions and recorded choices with their derived state and answer reply, newest first; filter by state, project or release and page with cursor. Merge client-side with harness::ask::list for authoritative transient state.",
        crate::questions::list_questions,
    );
    register(
        ctx,
        "kanban::question::record",
        "Record a material choice made by an agent without asking: append a question and its answer atomically, tagged recorded_by with the profile. Does not answer a harness ask.",
        crate::questions::record_question,
    );
    register(
        ctx,
        "kanban::sessions::links",
        "Which agent sessions changed which tickets: one row per ticket and session (first and latest change, how many, the latest kind and turn), recorded from the session of the agent turn that made each change. Filter by project (id or name; an empty string = no project), by ticket (uuid or key), by session, or by several sessions at once with session_ids (at most 50, e.g. a conversation and its subagents; each row names its session_id; more is invalid_request). An agent outside iii (Claude Code, Codex) is known by the session_id it gave with the change. A change by a person carries no session.",
        sessions_links,
    );
    register_here(
        ctx,
        session_project::PROJECT_FN,
        "Which project a conversation works on, by its iii session id: the project of the ticket it changed last, on this machine's board or the team's. For the widget beside the conversation in the iii app: params has the project (its milestones with their counts, when it is due, the ticket the conversation is on) and more, the ones it changed before; line says it in a few words; quiet is true when nothing changed for days. null when the conversation changed no ticket of a project. kanban::sessions::links lists every ticket it changed.",
        Some(json!({ "title": "See which project a conversation works on" })),
        session_project::session_project,
    );
    register_door(
        ctx,
        session_project::PROJECT_FN,
        session_project::for_the_team,
    );
    register_here(
        ctx,
        "kanban::agent::list",
        "List assignable agent profiles, resolved through iii-directory with a fallback to the configured agents folder.",
        None,
        agent_list,
    );
    register(
        ctx,
        "kanban::project::list",
        "List projects with their repositories, open_questions and live ticket counts (total, done, per column). Archived projects only with include_archived. Lists both boards on a machine of a team, the team's projects with board: \"team\"; a ticket created in one of those goes to the team board.",
        project_list,
    );
    register(
        ctx,
        "kanban::project::create",
        "Create a project: a named group of tickets with an optional lead and color. Names are unique (ASCII case ignored).",
        project_create,
    );
    register(
        ctx,
        "kanban::project::update",
        "Rename a project or change its description, lead, color or repos (owner/name; null clears lead, color or repos). The id accepts the project id or its name.",
        project_update,
    );
    register(
        ctx,
        "kanban::project::archive",
        "Archive a project. Its tickets stay; an archived project refuses new tickets. Archiving an archived project changes nothing.",
        project_archive,
    );
    register(
        ctx,
        "kanban::project::restore",
        "Put an archived project back. Restoring a project that is not archived changes nothing.",
        project_restore,
    );
    register_here(
        ctx,
        "kanban::project::agents",
        "Set how many agents may work on a project at once, by changing the dispatch rules that name it in the kanban configuration. A person decides this, never an agent. One more goes to the rule with the longest queue, one less comes from the one with the fewest running, and each keeps at least one. Returns the number before and after, and each rule's part; dry_run answers the same without changing anything. When the project would land with as many: kanban::overview::get with agents.",
        Some(json!({ "title": "Change how many agents a project has" })),
        said(limits::project_agents),
    );
    register_titled(
        ctx,
        "kanban::milestone::list",
        "See the milestones of a project",
        "List milestones, the steps of a project in their order, each with its due date, when it lands at the project's pace and how many days that is off (off_days, above 0 = late), its state (planned, active, ready: every ticket done and waiting for a person to complete it, completed) and its tickets by stage. Of one project (id or name), or of every project that is not archived. Completed ones only with include_completed.",
        milestones::milestone_list,
    );
    register_titled(
        ctx,
        "kanban::milestone::get",
        "See one milestone and its tickets",
        "Read one milestone with its tickets, as compact rows: the ones still to be done, or every one with tickets: \"all\". Give its id, or its name with the project.",
        milestones::milestone_get,
    );
    register_titled(
        ctx,
        "kanban::milestone::create",
        "Add a milestone to a project",
        "Add a milestone to a project: a step with a name and a due date (target_at, YYYY-MM-DD), last unless after says which one it follows (null = first). Names are unique in a project. Then put tickets in it with add_milestones on kanban::ticket::update, or milestones on kanban::ticket::create.",
        said(milestones::milestone_create),
    );
    register_titled(
        ctx,
        "kanban::milestone::update",
        "Change a milestone",
        "Rename a milestone, or change its description, its dates (null clears one) or its place in the project (order, from 1; the others make room). Give its id, or its name with the project.",
        said(milestones::milestone_update),
    );
    register_titled(
        ctx,
        "kanban::milestone::complete",
        "Complete a milestone",
        "Mark a milestone as completed. A person decides this, never an agent. Its tickets that are not done must go somewhere: move_open_to is another open milestone of the project (id or name), or null to leave them in none; it is required when there are such tickets. Returns the milestone and the tickets moved.",
        said(milestones::milestone_complete),
    );
    register_titled(
        ctx,
        "kanban::milestone::reopen",
        "Reopen a completed milestone",
        "Open a completed milestone again. A person decides this, never an agent. Tickets moved out when it was completed do not come back.",
        said(milestones::milestone_reopen),
    );
    register_titled(
        ctx,
        "kanban::milestone::delete",
        "Delete a milestone",
        "Delete a milestone and take its tickets out of it; they stay in the project. A person decides this, never an agent. A completed one is reopened first.",
        said(milestones::milestone_delete),
    );
    register_titled(
        ctx,
        choices::PROJECTS_FN,
        "List the projects a widget can show",
        "Read-only. The projects that are not archived, without the runs of the agent kits, as the choices of a widget's form: { options: [{ value, label, detail? }] }, at most 64, value 'any' first, for every project. kanban::overview::get reads them.",
        choices::project_options,
    );
    register_titled(
        ctx,
        choices::MILESTONES_FN,
        "List the milestones a widget can show",
        "Read-only. The open milestones of the projects of kanban::project::options as the choices of a widget's form: { options: [{ value, label, detail? }] }, at most 64, value 'any' first, for the next one due; of more, the ones due last are left out. kanban::milestone::list reads them.",
        choices::milestone_options,
    );
    register(
        ctx,
        "kanban::release::list",
        "List releases by target date then name, each with open_questions and its derived status (planned, active, released), live ticket counts, how many tickets were reopened after shipping, and a per-project breakdown. Lists both boards on a machine of a team, the team's releases with board: \"team\".",
        release_list,
    );
    register(
        ctx,
        "kanban::release::create",
        "Create a release with an optional target date (YYYY-MM-DD). Names are unique (ASCII case ignored). Its status is derived from its tickets.",
        release_create,
    );
    register(
        ctx,
        "kanban::release::update",
        "Rename a release or change its description or target date (null clears the date). The id accepts the release id or its name.",
        release_update,
    );
    register(
        ctx,
        "kanban::release::ship",
        "Mark a release as released. Live tickets that are not done must go somewhere: move_open_to is another unreleased release (id or name), or null to take them out of any release; it is required when there are such tickets. Returns the release and the tickets moved.",
        release_ship,
    );
    register(
        ctx,
        "kanban::release::reopen",
        "Clear a release's released date. Tickets moved out when it shipped do not come back.",
        release_reopen,
    );
    register(
        ctx,
        "kanban::release::delete",
        "Delete a release no ticket references (soft-deleted tickets included).",
        release_delete,
    );
    register(
        ctx,
        "kanban::label::convert",
        "Turn a label into a project, a release or a milestone: create one (or reuse the one with that name, or pass an existing id) and file every ticket carrying the label under it. A milestone needs its project; a ticket without a project gets it, and one already in another milestone of it is in both. Reports which tickets were added, already there, in another project/release (kept unless replace) or deleted (skipped). Running it twice adds nothing; dry_run changes nothing.",
        label_convert,
    );
    register_with(
        ctx,
        mentions::SEARCH_FN,
        "Search live tickets for the chat @kanban mention menu, by key (KAN-12, 12) or title words; best match first.",
        Some(mention_search_metadata()),
        mention_search,
    );
    register_with(
        ctx,
        mentions::GET_FN,
        "Resolve a @kanban(id=…) chat mention to its pill, preview card and agent summary; null for an unknown id. Declares the kanban mention provider.",
        Some(mentions::provider().metadata()),
        mention_get,
    );
    register_with(
        ctx,
        mentions::PROJECT_SEARCH_FN,
        "Search the projects that are not archived for the chat @kanban-project mention menu, by name; best match first.",
        Some(mention_search_metadata()),
        mention_project_search,
    );
    register_with(
        ctx,
        mentions::PROJECT_GET_FN,
        "Resolve a @kanban-project(id=…) chat mention to its pill, preview card and agent summary; null for an unknown id. Declares the kanban-project mention provider.",
        Some(mentions::project_provider().metadata()),
        mention_project_get,
    );
    register_with(
        ctx,
        mentions::MILESTONE_SEARCH_FN,
        "Search milestones for the chat @kanban-milestone mention menu, by their name or their project's; best match first, open ones before completed ones.",
        Some(mention_search_metadata()),
        mention_milestone_search,
    );
    register_with(
        ctx,
        mentions::MILESTONE_GET_FN,
        "Resolve a @kanban-milestone(id=…) chat mention to its pill, preview card and agent summary; null for an unknown id. Declares the kanban-milestone mention provider.",
        Some(mentions::milestone_provider().metadata()),
        mention_milestone_get,
    );
    register(
        ctx,
        "kanban::inbox::list",
        "What asks for the attention of the person of this machine, on both boards, newest first: tickets assigned to them, questions that wait for an answer, mentions (@name), replies in their threads and comments on their tickets, each with read, and how many are not read.",
        inbox::list,
    );
    register(
        ctx,
        "kanban::inbox::read",
        "Mark notices as read, by ids or all of them up to a time. Returns how many are left. People only.",
        inbox::read,
    );
    register(
        ctx,
        "kanban::member::list",
        "The people of the team board: id is what a ticket's assignee and a comment's author say for them (user is the person of this machine), with whether they are connected now. Without a team board, only you.",
        team::people,
    );
    register(
        ctx,
        "kanban::member::invite",
        "Make an invite to the team: with name for that person, or for another machine of a member, and it works once; without it for anybody who has it, each under a name of their own. It is good for a week and is for everything the team shares on that engine, this board among it. Send its link: it opens the person's own console and asks them to join. People only; for others than yourself, admins only.",
        team::invite,
    );
    register(
        ctx,
        "kanban::member::remove",
        "Take a member off the team, with all their machines and from everything it shares on that engine, or an open invite back. It works at once; what they wrote stays. People only, admins only.",
        team::remove,
    );
    register_here(
        ctx,
        "kanban::team::setup",
        "Open the board of this machine to its team. When the engine has no team yet, name is what the others call you and url the address they reach this engine at. The tickets get a prefix of their own (TEAM unless the board has one). Then kanban::member::invite. Needs the identity worker. People only.",
        None,
        team::setup,
    );
    register_here(
        ctx,
        "kanban::team::join",
        "Join a team with an invite (its link works too), or open the board of a server this machine joined already. The board of this machine stays, next to it. The answer says whether the team board is connected; code KEY_PREFIX_TAKEN: both boards number their tickets alike, and kanban::board::rekey here connects it. Needs the identity worker. People only.",
        None,
        remote::join,
    );
    register_here(
        ctx,
        "kanban::team::leave",
        "Close the team board on this machine. What you wrote stays there, and this machine stays on the team: kanban::team::join with its server opens the board again. People only.",
        None,
        remote::leave,
    );
    register_here(
        ctx,
        "kanban::team::share",
        "Move a project, or some tickets with their subtasks, from this machine's board to the team's, with comments and history. They get keys of the team board; the old ones still find them. dry_run answers what would move. People only.",
        None,
        share::share,
    );
    register_here(
        ctx,
        "kanban::backup::list",
        "The copies of the board file: one of each day that had a write, and the ones that were asked for.",
        None,
        backup::list,
    );
    register_here(
        ctx,
        "kanban::backup::create",
        "Copy the board file now. This copy is never removed on its own. People only.",
        None,
        backup::create,
    );
    register_here(
        ctx,
        "kanban::backup::restore",
        "Put a copy of the board file back, after copying the board as it is. Everything written since is gone from the board. People only.",
        None,
        backup::restore,
    );

    // The machines of the team.
    let internal = || Some(json!({ "internal": true, "trace_hidden": true }));
    register_here(
        ctx,
        team::HELLO_FN,
        "Internal: a machine of the team says who it is.",
        internal(),
        team::hello,
    );
    register_here(
        ctx,
        team::CALL_FN,
        "Internal: a machine of the team runs a function of this board.",
        internal(),
        team::call,
    );
    register_here(
        ctx,
        team::NAMES_FN,
        "Internal: the names on this board and of its agents, which somebody new on the team cannot take.",
        internal(),
        team::names,
    );
    register_door(ctx, questions::MIRROR_FN, questions::mirror_entries);
    register_door(ctx, share::PLAN_FN, share::import_plan);
    register_door(ctx, share::IMPORT_FN, share::import);
}
