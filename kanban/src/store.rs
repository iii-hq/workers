//! The board file: `<data_path>/board.json`, one JSON document holding every
//! ticket (soft-deleted rows included) with its comments and activity inline.
//! Reads are lock-free; every mutation runs read → mutate → atomic write
//! under one mutex so concurrent function calls never interleave on disk.
//! The board as last read is kept in memory while the file stays as it was
//! ([`Seen`]): a read costs a look at the file, not a parse of it.
//!
//! The file carries `version`. Older versions are brought up to date as they
//! are read ([`upgrade`]) and written back as [`BOARD_VERSION`], after a
//! one-time copy of the original to `board.v<N>.json` (older workers would
//! drop newly added fields on their next write); a file written by a newer
//! worker is refused on read, so no mutation ever overwrites it. A field this
//! worker doesn't know is kept, wherever it is ([`Extra`]).
//!
//! The plans of the tickets ([`Plan`]) have a file of their own beside it,
//! `plans.json`: an agent may write its plan every minute, and writing a board
//! of 3,000 tickets costs four times what a person may wait for. A write that
//! changes only a plan writes only that file. One that can't be read hides the
//! plans and nothing else, and is never overwritten.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use iii_sdk::errors::Error;
use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::KanbanConfig;
use crate::session_links::Caller;
use crate::shared::Shared;
use crate::stages::Stages;

/// The fields of a stored object that this worker doesn't know, as they were
/// read: a write puts them back.
pub type Extra = serde_json::Map<String, Value>;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Change {
    pub field: String,
    pub from: Value,
    pub to: Value,
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Comment {
    pub id: String,
    pub ticket_id: String,
    /// Set for a reply; replies stay one level deep.
    #[serde(default)]
    pub parent_id: Option<String>,
    pub body: String,
    /// Agent profile id, or `user`.
    pub author: String,
    /// See [`Activity::owner`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<Question>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
    /// Agent profile that recorded a material choice without asking a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_by: Option<String>,
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Question {
    pub session_id: String,
    pub question_id: String,
    pub questions: Vec<crate::questions::AskQuestion>,
    pub about: Option<crate::questions::AskAbout>,
    /// Unix epoch milliseconds, as stored by the harness.
    pub asked_at: i64,
    /// On a team board, the machine the asking agent runs on
    /// ([`crate::members::Machine::id`]): only its harness can take the
    /// answer. Absent when the agent runs next to the board.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_on: Option<String>,
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Answer {
    pub answer_text: String,
    pub by: Option<crate::questions::AnswerBy>,
    pub outcome: crate::questions::AnswerOutcome,
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Activity {
    pub id: String,
    pub ticket_id: String,
    pub seq: u64,
    /// ticket.created | ticket.updated | ticket.moved | ticket.deleted | ticket.restored | comment.created
    #[serde(rename = "type")]
    pub kind: String,
    pub actor: String,
    /// On a team board, whose agent `actor` is: the member on whose machine it runs. Absent for a person, and
    /// for an agent of the machine that holds the board.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<Vec<Change>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_id: Option<String>,
    /// The agent session whose turn made this change (`iii.session.id` in the call's baggage); absent for a
    /// person in the console or any caller outside an agent turn. See `session_links`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The turn of that session (`iii.message.id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    /// The harness told which session it was. Without it the call only said so, as an agent outside iii does and any
    /// agent could, or the entry is older than this field.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub session_known: bool,
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Extra,
}

/// One badge on a ticket: a lucide icon name (`alarm-clock`, `calendar`,
/// `flag`) and a short text.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Pill {
    pub icon: String,
    pub text: String,
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Extra,
}

/// Who is working on a ticket, from `kanban::ticket::claim` until the ticket
/// goes back a column, is closed, or is given to someone else.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Claim {
    /// Agent profile id, or `user`.
    pub by: String,
    /// See [`Activity::owner`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// The agent session that claimed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The column the ticket was in once claimed.
    pub status: String,
    pub at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Ticket {
    /// Internal uuid.
    pub id: String,
    /// Human-readable id, e.g. KAN-1.
    pub key: String,
    /// The keys it had before its board got another prefix, oldest first; they still find it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub former_keys: Vec<String>,
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// Column id.
    pub status: String,
    pub priority: String,
    /// Agent profile id, `user`, or a member of the team board.
    #[serde(default)]
    pub assignee: Option<String>,
    /// On a team board, the member whose agent the assignee is: the one who
    /// assigned it. See [`Activity::owner`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee_owner: Option<String>,
    /// Who is working on it now ([`Claim`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<Claim>,
    #[serde(default)]
    pub labels: Vec<String>,
    /// Small icon-and-text badges another worker pins on the ticket (a due
    /// date, a priority, an alarm). Shown on the card and the ticket page.
    #[serde(default)]
    pub pills: Vec<Pill>,
    /// Uuid of the parent ticket. One level deep: a parent has no parent.
    #[serde(default)]
    pub parent_id: Option<String>,
    /// Uuid of the project (several tickets, independent of the release).
    #[serde(default)]
    pub project_id: Option<String>,
    /// Uuid of the release.
    #[serde(default)]
    pub release_id: Option<String>,
    /// Position inside its column.
    #[serde(default)]
    pub order: u64,
    pub created_at: String,
    pub updated_at: String,
    /// Set when soft-deleted; the row stays on disk.
    #[serde(default)]
    pub deleted_at: Option<String>,
    /// The key this ticket has on the team board it was moved to. The row
    /// here is deleted, and a reference to it leads there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<String>,
    #[serde(default = "default_actor")]
    pub created_by: String,
    #[serde(default)]
    pub comments: Vec<Comment>,
    #[serde(default)]
    pub activity: Vec<Activity>,
    /// Uuids of the milestones the ticket is in, all of its project, in their
    /// order when they were set.
    #[serde(default)]
    pub milestone_ids: Vec<String>,
    /// The day it should be done, `YYYY-MM-DD`.
    #[serde(default)]
    pub due_at: Option<String>,
    /// When it first entered a column of work, review or done.
    #[serde(default)]
    pub started_at: Option<String>,
    /// When it last entered done; empty while it is anywhere else.
    #[serde(default)]
    pub done_at: Option<String>,
    /// What done means, a line each.
    #[serde(default)]
    pub criteria: Vec<Criterion>,
    /// Uuids of the tickets it comes after, in the order they were set, deleted ones too; absent when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after_ids: Vec<String>,
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Extra,
}

/// One line of what done means for a ticket.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Criterion {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub met: bool,
    /// How it is known to be met.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof: Option<Proof>,
    /// Who said so (agent profile id, or `user`), and when.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// See [`Activity::owner`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Extra,
}

/// How a criterion is known to be met: a few words (`12 tests`) and, when there
/// is something to open, its link.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Proof {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum StepState {
    #[default]
    Todo,
    Doing,
    Done,
}

/// The steps an agent says it will take on a ticket, and what it is doing now.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Plan {
    #[serde(default)]
    pub steps: Vec<PlanStep>,
    /// What is being done now, in a few words.
    #[serde(default)]
    pub doing: Option<String>,
    /// The session of the agent's turn that wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Agent profile id, or `user`.
    #[serde(default = "default_actor")]
    pub by: String,
    /// See [`Activity::owner`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub at: String,
    /// The sessions that wrote it, each with its last write, the newest last.
    /// In the file only: who works on what goes by it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(skip)]
    pub writers: Vec<PlanWriter>,
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Extra,
}

/// A session's last write of a plan.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanWriter {
    pub session_id: String,
    pub by: String,
    pub at: String,
    /// See [`Activity::session_known`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub known: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The sessions a plan remembers.
const MAX_WRITERS: usize = 8;

impl Plan {
    /// Cleared: it stays in the file for when that was and who did it, and is
    /// shown nowhere.
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty() && self.doing.is_none()
    }

    /// As an answer has it.
    pub fn shown(&self) -> Option<Self> {
        (!self.is_empty()).then(|| Self {
            writers: Vec::new(),
            ..self.clone()
        })
    }

    /// Stamp a write of the caller's.
    pub fn written(&mut self, caller: Option<Caller>, by: &str, at: &str) {
        // A plan written by hand may name its session here alone.
        if let Some(last) = self.session_id.take().filter(|_| self.writers.is_empty()) {
            self.writers.push(PlanWriter {
                session_id: last,
                by: self.by.clone(),
                at: self.at.clone(),
                ..PlanWriter::default()
            });
        }
        let session_id = caller.as_ref().map(|caller| caller.session_id.clone());
        if let Some(Caller {
            session_id, known, ..
        }) = caller
        {
            // What only says it is a session doesn't take the place of what is known to be it.
            let mut before = None;
            self.writers.retain(|writer| {
                let same = writer.session_id == session_id && (known || !writer.known);
                before = before.take().or(same.then(|| writer.clone()));
                !same
            });
            self.writers.push(PlanWriter {
                session_id,
                by: by.to_string(),
                at: at.to_string(),
                known,
                ..before.unwrap_or_default()
            });
            let old = self.writers.len().saturating_sub(MAX_WRITERS);
            self.writers.drain(..old);
        }
        self.session_id = session_id;
        self.by = by.to_string();
        self.owner = crate::members::owner_of(by);
        self.at = at.to_string();
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlanStep {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub state: StepState,
    /// When it last changed state; absent while it never did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Extra,
}

pub fn default_actor() -> String {
    "user".to_string()
}

/// A named group of tickets (a product area), independent of releases.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Project {
    pub id: String,
    /// Unique among projects (trimmed, ASCII case ignored).
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Agent profile id, or `user`.
    #[serde(default)]
    pub lead: Option<String>,
    /// blue | purple | teal | green | amber | rose.
    #[serde(default)]
    pub color: Option<String>,
    /// GitHub repositories, each written as `owner/name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repos: Option<Vec<String>>,
    /// The label this project was converted from, if any.
    #[serde(default)]
    pub source_label: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// Set when archived; an archived project refuses new tickets.
    #[serde(default)]
    pub archived_at: Option<String>,
    /// Its id on the team board it was moved to; it is archived here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<String>,
    /// When the number of agents it may have changed, the oldest first: who made its pace
    /// ([`crate::limits::speed`]). In the file only, no answer has it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(skip)]
    pub agents_changes: Vec<LimitChange>,
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Extra,
}

/// The agents a project may have at once went from one number to another.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LimitChange {
    pub at: String,
    pub from: u32,
    pub to: u32,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A deliverable that tickets are filed under. Its status is derived from the
/// tickets; only `released_at` is stored.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Release {
    pub id: String,
    /// Unique among releases (trimmed, ASCII case ignored).
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// `YYYY-MM-DD`.
    #[serde(default)]
    pub target_at: Option<String>,
    #[serde(default)]
    pub released_at: Option<String>,
    /// The label this release was converted from, if any.
    #[serde(default)]
    pub source_label: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Extra,
}

/// A step of one project, in order, with a due date. Its counts, its state and
/// the day it lands are worked out from its tickets ([`crate::milestones`]);
/// only that a person completed it is stored.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Milestone {
    pub id: String,
    pub project_id: String,
    /// Unique in its project (trimmed, ASCII case ignored).
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// The day it is due, `YYYY-MM-DD`.
    #[serde(default)]
    pub target_at: Option<String>,
    /// The day work on it is meant to start, `YYYY-MM-DD`.
    #[serde(default)]
    pub start_at: Option<String>,
    /// Its place in the project, from 1.
    #[serde(default)]
    pub order: u64,
    #[serde(default)]
    pub completed_at: Option<String>,
    #[serde(default)]
    pub completed_by: Option<String>,
    /// The label this milestone was converted from, if any.
    #[serde(default)]
    pub source_label: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// Set when deleted; the row stays on disk, in no answer.
    #[serde(default)]
    pub deleted_at: Option<String>,
    /// Its id on the team board its project was moved to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<String>,
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Extra,
}

/// The newest board file version this worker reads and writes.
pub const BOARD_VERSION: u32 = 4;

/// Cloning a board is free, and changing the clone copies only the part that
/// is changed ([`Shared`]).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Board {
    #[serde(default = "one")]
    pub version: u32,
    #[serde(default = "one_u64")]
    pub next_number: u64,
    #[serde(default)]
    pub tickets: Shared<IndexMap<String, Ticket>>,
    #[serde(default)]
    pub projects: Shared<IndexMap<String, Project>>,
    #[serde(default)]
    pub releases: Shared<IndexMap<String, Release>>,
    #[serde(default)]
    pub milestones: Shared<IndexMap<String, Milestone>>,
    /// The plan of each ticket that has one, by ticket id: in `plans.json`, not
    /// in the board file.
    #[serde(skip)]
    pub plans: Shared<IndexMap<String, Plan>>,
    #[serde(flatten)]
    pub extra: Extra,
}

fn one() -> u32 {
    1
}

fn one_u64() -> u64 {
    1
}

impl Default for Board {
    fn default() -> Self {
        Self {
            version: BOARD_VERSION,
            next_number: 1,
            tickets: Shared::default(),
            projects: Shared::default(),
            releases: Shared::default(),
            milestones: Shared::default(),
            plans: Shared::default(),
            extra: Extra::new(),
        }
    }
}

impl Board {
    pub fn empty() -> Self {
        Self::default()
    }

    /// A ticket's plan, `None` when it has none or it was cleared.
    pub fn plan(&self, ticket_id: &str) -> Option<&Plan> {
        self.plans.get(ticket_id).filter(|plan| !plan.is_empty())
    }

    /// Whether everything the board file holds (the plans are not in it) is what
    /// `other` holds, untouched since one was cloned from the other.
    fn same_rows(&self, other: &Self) -> bool {
        self.version == other.version
            && self.next_number == other.next_number
            && self.tickets.same(&other.tickets)
            && self.projects.same(&other.projects)
            && self.releases.same(&other.releases)
            && self.milestones.same(&other.milestones)
            && self.extra == other.extra
    }
}

/// A missing file is an empty board; anything else that fails is an error
/// the caller surfaces instead of silently starting a new board over a
/// corrupt one. `config` says what the columns mean, which bringing an older
/// file up to date asks.
pub async fn read_board(file: &Path, config: &KanbanConfig) -> Result<Board, String> {
    read_stored(file, config).await.map(|(board, _)| board)
}

/// [`read_board`] plus the version the file was stored with (the current one
/// for a missing file).
async fn read_stored(file: &Path, config: &KanbanConfig) -> Result<(Board, u32), String> {
    let raw = match tokio::fs::read_to_string(file).await {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok((Board::empty(), BOARD_VERSION));
        }
        Err(error) => {
            return Err(format!(
                "cannot read board file {}: {error}",
                file.display()
            ));
        }
    };
    // Probe the version first: a newer file may not fit this worker's model,
    // and "version 3" is a better error than whatever field failed to parse.
    #[derive(Deserialize)]
    struct Probe {
        version: Option<u32>,
    }
    let probe: Probe = serde_json::from_str(&raw)
        .map_err(|error| format!("board file {} is not valid JSON: {error}", file.display()))?;
    if let Some(version) = probe.version.filter(|version| *version > BOARD_VERSION) {
        return Err(format!(
            "board file {} is version {version}, newer than the version {BOARD_VERSION} this worker understands; update the kanban worker (the file was left untouched)",
            file.display()
        ));
    }
    let mut board: Board = serde_json::from_str(&raw)
        .map_err(|error| format!("board file {} is not valid JSON: {error}", file.display()))?;
    let stored = board.version;
    if stored < BOARD_VERSION {
        upgrade(&mut board, &config.stages());
    }
    if board.next_number < 1 {
        board.next_number = 1;
    }
    Ok((board, stored))
}

/// When a ticket was started and when it was done, by its moves and by what its
/// columns mean now. A column the board no longer has says only that the ticket
/// was not done there.
pub(crate) fn worked<'a>(
    ticket: &'a Ticket,
    stages: &Stages,
) -> (Option<&'a str>, Option<&'a str>) {
    let mut entries: Vec<&Activity> = ticket.activity.iter().collect();
    entries.sort_by_key(|entry| entry.seq);
    let (mut started, mut done) = (None, None);
    for entry in entries {
        for change in entry.changes.iter().flatten() {
            let Some(status) = (change.field == "status")
                .then(|| change.to.as_str())
                .flatten()
            else {
                continue;
            };
            let Some(stage) = stages.known(status) else {
                done = None;
                continue;
            };
            if stage.is_started() && started.is_none() {
                started = Some(entry.at.as_str());
            }
            if stage != crate::stages::Stage::Done {
                done = None;
            } else if done.is_none() {
                done = Some(entry.at.as_str());
            }
        }
    }
    (started, done)
}

/// Bring a board of an older version up to date in memory. Version 4 brought
/// milestones, criteria and the dates of a ticket's work: when each ticket was
/// started and done is read back from its own activity. What the activity
/// doesn't say stays empty, but for a done ticket: it takes its last write.
pub fn upgrade(board: &mut Board, stages: &Stages) {
    board.version = BOARD_VERSION;
    for ticket in board.tickets.values_mut() {
        let (started, done) = worked(ticket, stages);
        let (started, done) = (started.map(String::from), done.map(String::from));
        let is_done = stages.of(&ticket.status) == crate::stages::Stage::Done;
        ticket.started_at = ticket.started_at.take().or(started);
        ticket.done_at = is_done.then(|| {
            ticket
                .done_at
                .take()
                .or(done)
                .unwrap_or_else(|| ticket.updated_at.clone())
        });
    }
}

/// Keep the file as an older worker wrote it, next to it as `board.v<N>.json`,
/// before the first write that upgrades it. An existing copy is never replaced.
async fn keep_old_version(file: &Path, stored: u32) -> Result<(), String> {
    let copy = file.with_file_name(format!("board.v{stored}.json"));
    if tokio::fs::try_exists(&copy).await.unwrap_or(false) {
        return Ok(());
    }
    // Through a temp file, so a crash never leaves a truncated copy that the next write would trust.
    let temp = PathBuf::from(format!("{}.tmp", copy.display()));
    let filled = async { tokio::fs::copy(file, &temp).await.map(drop) };
    swap_in(&temp, &copy, filled)
        .await
        .map(drop)
        .map_err(|error| {
            format!(
                "cannot keep a copy of {} as {}: {error}",
                file.display(),
                copy.display()
            )
        })
}

/// Give what `filled` writes in `temp` the name `file`: whole, or `file` stays as it was and `temp` is gone. The disk
/// has the content before the name changes, and the change before this returns. Returns the file as it was left.
async fn swap_in(
    temp: &Path,
    file: &Path,
    filled: impl Future<Output = std::io::Result<()>>,
) -> std::io::Result<Seen> {
    let swapped = async {
        filled.await?;
        let content = tokio::fs::File::options().write(true).open(temp).await?;
        content.sync_all().await?;
        // Looked at before the rename, which keeps all of it: afterwards, the name could be another writer's file.
        let seen = Seen::of(temp).await;
        tokio::fs::rename(temp, file).await?;
        Ok(seen)
    }
    .await;
    match &swapped {
        Ok(_) => sync_folder(file).await,
        Err(_) => drop(tokio::fs::remove_file(temp).await),
    }
    swapped
}

/// Have the disk hold the names in a file's folder. Some systems can't (Windows, a few network disks), and there the
/// system says when: the file is whole all the same.
async fn sync_folder(file: &Path) {
    let folder = file.parent().unwrap_or(file);
    let synced = async { tokio::fs::File::open(folder).await?.sync_all().await };
    if let Err(error) = synced.await {
        tracing::debug!(folder = %folder.display(), %error, "the folder can't be put on the disk at once");
    }
}

/// Write to a sibling temp file, then rename: a crash mid-write never leaves
/// a truncated board behind. Returns the file as it was left.
pub async fn write_board(file: &Path, board: &Board) -> Result<Seen, String> {
    replace(file, board).await
}

async fn replace(file: &Path, content: &impl Serialize) -> Result<Seen, String> {
    if let Some(parent) = file.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    let mut body = serde_json::to_string_pretty(content).map_err(|error| error.to_string())?;
    body.push('\n');
    let temp = PathBuf::from(format!(
        "{}.{}.{}.tmp",
        file.display(),
        std::process::id(),
        chrono::Utc::now().timestamp_millis()
    ));
    swap_in(&temp, file, tokio::fs::write(&temp, body))
        .await
        .map_err(|error| format!("cannot write {}: {error}", file.display()))
}

/// The version of `plans.json`.
const PLANS_VERSION: u32 = 1;

#[derive(Clone, Serialize, Deserialize)]
struct PlansFile {
    version: u32,
    #[serde(default)]
    plans: Shared<IndexMap<String, Plan>>,
    #[serde(flatten)]
    extra: Extra,
}

impl Default for PlansFile {
    fn default() -> Self {
        Self {
            version: PLANS_VERSION,
            plans: Shared::default(),
            extra: Extra::new(),
        }
    }
}

/// `plans.json` as it was last read or written. `Err` says why it can't be read.
#[derive(Clone)]
struct KeptPlans {
    seen: Seen,
    content: Result<PlansFile, String>,
}

impl KeptPlans {
    async fn read(file: &Path) -> Self {
        let seen = Seen::of(file).await;
        let content = match tokio::fs::read_to_string(file).await {
            Ok(raw) => serde_json::from_str(&raw)
                .map_err(|error| error.to_string())
                .and_then(|found: PlansFile| match found.version {
                    ..=PLANS_VERSION => Ok(found),
                    newer => Err(format!("it is version {newer}, of a newer kanban worker")),
                }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(PlansFile::default()),
            Err(error) => Err(error.to_string()),
        };
        if let Err(error) = &content {
            tracing::warn!(file = %file.display(), %error, "the tickets' plans cannot be read");
        }
        Self { seen, content }
    }

    fn plans(&self) -> Shared<IndexMap<String, Plan>> {
        self.content
            .as_ref()
            .map(|file| file.plans.clone())
            .unwrap_or_default()
    }
}

/// What tells one state of a file from another without reading it. Every write
/// here replaces the file by a new one, and an edit by hand moves its time or
/// its size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen(Option<(std::time::SystemTime, u64, u64)>);

impl Seen {
    /// The file as it is now; a missing one is a state too.
    async fn of(file: &Path) -> Self {
        Self(tokio::fs::metadata(file).await.ok().and_then(|found| {
            #[cfg(unix)]
            let inode = std::os::unix::fs::MetadataExt::ino(&found);
            #[cfg(not(unix))]
            let inode = 0;
            Some((found.modified().ok()?, found.len(), inode))
        }))
    }
}

/// Live configuration shared by every handler; swapped whole on reload.
pub type ConfigCell = Arc<RwLock<KanbanConfig>>;

pub fn config_snapshot(cell: &ConfigCell) -> KanbanConfig {
    cell.read().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Why a mutation was refused: a plain message, or an error with a code of
/// its own. `?` on a `Result<_, String>` makes the first.
#[derive(Debug)]
pub struct Refused(pub Error);

impl Refused {
    pub fn coded(code: &str, message: impl Into<String>) -> Self {
        Self(Error::Remote {
            code: code.to_string(),
            message: message.into(),
            stacktrace: None,
        })
    }
}

impl From<String> for Refused {
    fn from(message: String) -> Self {
        Self(crate::functions::refused(message))
    }
}

impl From<Refused> for Error {
    fn from(refused: Refused) -> Self {
        refused.0
    }
}

/// The board as it was last read or written, and the state of the file then.
#[derive(Clone)]
struct Kept {
    file: PathBuf,
    seen: Seen,
    /// The version the file has. While it is an older one, the board in memory
    /// also follows from what the columns meant.
    stored: u32,
    stages: Stages,
    board: Board,
    plans: KeptPlans,
}

pub struct BoardStore {
    config: ConfigCell,
    write_lock: tokio::sync::Mutex<()>,
    written: Arc<tokio::sync::Notify>,
    kept: std::sync::Mutex<Option<Kept>>,
}

/// The board under the write lock, for a change that waits on something else
/// in between: every other write waits for it.
pub struct Exclusive<'a> {
    store: &'a BoardStore,
    _serialized: tokio::sync::MutexGuard<'a, ()>,
}

impl BoardStore {
    pub fn new(config: ConfigCell) -> Self {
        Self {
            config,
            write_lock: tokio::sync::Mutex::new(()),
            written: Default::default(),
            kept: std::sync::Mutex::new(None),
        }
    }

    pub fn config(&self) -> KanbanConfig {
        config_snapshot(&self.config)
    }

    /// Notified after every write of the board or of its plans; for one listener.
    pub fn written(&self) -> Arc<tokio::sync::Notify> {
        self.written.clone()
    }

    pub async fn read(&self) -> Result<Board, String> {
        self.load(&self.config()).await.map(|kept| kept.board)
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, Option<Kept>> {
        self.kept.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The board as its files have it: from memory while they are as they were,
    /// else the one that changed is read again. What is known is taken at once:
    /// another call may put another folder's board in memory while this one reads.
    async fn load(&self, config: &KanbanConfig) -> Result<Kept, String> {
        let file = config.board_file();
        let plans_file = config.plans_file();
        // Looked at before they are read: a file replaced in between is read again next time.
        let seen = Seen::of(&file).await;
        let plans_seen = Seen::of(&plans_file).await;
        let stages = config.stages();
        let known = self.kept().clone().filter(|kept| kept.file == file);
        let plans = known
            .as_ref()
            .filter(|kept| kept.plans.seen == plans_seen)
            .map(|kept| kept.plans.clone());
        let rows = known.filter(|kept| {
            kept.seen == seen && (kept.stored == BOARD_VERSION || kept.stages == stages)
        });
        if let (Some(kept), Some(_)) = (&rows, &plans) {
            return Ok(kept.clone());
        }
        let (mut board, stored) = match rows {
            Some(kept) => (kept.board, kept.stored),
            None => read_stored(&file, config).await?,
        };
        let plans = match plans {
            Some(plans) => plans,
            None => KeptPlans::read(&plans_file).await,
        };
        board.plans = plans.plans();
        let kept = Kept {
            file,
            seen,
            stored,
            stages,
            board,
            plans,
        };
        *self.kept() = Some(kept.clone());
        Ok(kept)
    }

    pub async fn exclusive(&self) -> Exclusive<'_> {
        Exclusive {
            store: self,
            _serialized: self.write_lock.lock().await,
        }
    }

    /// Read → mutate → write, serialized. The mutation works on a clone, and a
    /// file is rewritten only when it succeeds and changed something in it, so a
    /// rejected call leaves the board untouched, in memory too. An older file
    /// is rewritten by the first mutation that succeeds.
    pub async fn update<T>(
        &self,
        mutate: impl FnOnce(&mut Board, &KanbanConfig) -> Result<T, Refused>,
    ) -> Result<T, Refused> {
        self.exclusive().await.update(mutate).await
    }
}

impl Exclusive<'_> {
    pub async fn read(&self) -> Result<Board, String> {
        self.store.read().await
    }

    pub async fn update<T>(
        &self,
        mutate: impl FnOnce(&mut Board, &KanbanConfig) -> Result<T, Refused>,
    ) -> Result<T, Refused> {
        let config = self.store.config();
        let mut kept = self.store.load(&config).await?;
        let mut board = kept.board.clone();
        let result = mutate(&mut board, &config)?;
        let plans = match board.plans == kept.board.plans {
            true => None,
            false => Some(next_plans(&config.plans_file(), &kept.plans, &board)?),
        };
        // The board first: when it can't be brought to this version, a refused plan is in no file.
        if kept.stored < BOARD_VERSION || !board.same_rows(&kept.board) || !kept.file.exists() {
            if kept.stored < BOARD_VERSION {
                keep_old_version(&kept.file, kept.stored).await?;
            }
            crate::backup::daily(&config).await;
            kept.seen = write_board(&kept.file, &board).await?;
            kept.stored = BOARD_VERSION;
            kept.board = board;
        }
        if let Some(content) = plans {
            kept.plans = KeptPlans {
                seen: replace(&config.plans_file(), &content).await?,
                content: Ok(content),
            };
        }
        kept.board.plans = kept.plans.plans();
        *self.store.kept() = Some(kept);
        self.store.written.notify_one();
        Ok(result)
    }

    /// Put another board in place of the whole file, which nothing reads
    /// first: it may be a broken one. The plans of the tickets stay.
    pub async fn replace(&self, board: &Board) -> Result<(), String> {
        write_board(&self.store.config().board_file(), board).await?;
        self.store.written.notify_one();
        Ok(())
    }
}

/// The plans file with the board's plans in the place of `before`, what it has. The plan of a
/// ticket the board no longer has goes: nothing would show it again. One
/// that is only marked as deleted keeps its own.
fn next_plans(file: &Path, before: &KeptPlans, board: &Board) -> Result<PlansFile, String> {
    let mut content = before.content.clone().map_err(|error| {
        format!(
            "the plans file {} cannot be read ({error}), so nothing was written over it; ask a person to put it right or move it away, and go on with the ticket without a plan",
            file.display()
        )
    })?;
    content.version = PLANS_VERSION;
    content.plans = board.plans.clone();
    if content
        .plans
        .keys()
        .any(|id| !board.tickets.contains_key(id))
    {
        content.plans.retain(|id, _| board.tickets.contains_key(id));
    }
    Ok(content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_write_that_fails_half_way_leaves_the_old_file_and_nothing_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let (temp, file) = (
            dir.path().join("board.json.tmp"),
            dir.path().join("board.json"),
        );
        std::fs::write(&file, "old").unwrap();
        let full_disk = async {
            tokio::fs::write(&temp, "ne").await?;
            Err(std::io::Error::other("no space left"))
        };
        assert!(swap_in(&temp, &file, full_disk).await.is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");
        assert!(!temp.exists());

        swap_in(&temp, &file, tokio::fs::write(&temp, "new"))
            .await
            .unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new");
        assert!(!temp.exists());
    }
}
