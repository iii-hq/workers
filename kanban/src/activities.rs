//! The activity provider `kanban` (kind `ticket`): the tickets that are in
//! progress, as work in the local control plane (ARCHITECTURE-empresa §1.2).
//!
//! - `external_id` is the ticket's uuid; the activity id follows from it, so a
//!   session the dispatch starts can name its ticket before anyone has seen it.
//! - Published are the tickets in To do (`pending`, reason `to_do`) and those
//!   that were ever in a running or in-review column (`activity.columns`); the
//!   column they are in now gives the state. A ticket moved back to Backlog is
//!   `stopped` (`moved_back`, or `unfinished` when its agent ended with the work
//!   undone); to To do, `pending` again. Same activity throughout.
//! - `started_from` is the origin of whoever created the ticket (`console`
//!   for a person on the board).
//! - The `name` is `<KEY> · <title>`, local only. Nothing else the ticket's
//!   author wrote is published: not the description, the comments or the
//!   labels.
//! - The project is the harness project whose folders hold the folder the
//!   ticket's kanban project dispatches into, when exactly one does.
//! - A ticket raises no attention items: the questions are the harness's.
//! - The one command is `delegate` (see [`crate::dispatch::delegate`]).
//!
//! After every board write that changes a ticket, [`publish`] sends the
//! ticket's record (and its published subtasks') when something observes the
//! events.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use iii_activity::{
    ActivityRecord, CommandResponse, DesiredState, Handlers, Health, InspectResponse, KindManifest,
    ObservedState, ProviderManifest, ProviderRuntime, SnapshotPage, activity_id, now_ms,
};
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde::Deserialize;
use serde_json::json;

use crate::board;
use crate::config::{ColumnState, KanbanConfig};
use crate::dispatch;
use crate::functions::Ctx;
use crate::store::{Board, Ticket, config_snapshot};

pub const PROVIDER: &str = "kanban";
pub const KIND: &str = "ticket";
pub const LABEL: &str = "Ticket";
pub const ON_CHANGED_FN: &str = "kanban::activities::on-changed";

/// Why a ticket in a column nobody maps stopped being work.
pub const MOVED_BACK: &str = "moved_back";
/// Why a ticket in review waits.
pub const IN_REVIEW: &str = "in_review";
/// Why a ticket in To do is pending.
pub const TO_DO: &str = "to_do";
/// Why a canceled or deleted ticket stopped.
pub const CANCELED: &str = "canceled";

const HARNESS_PROJECTS_TIMEOUT_MS: u64 = 2_000;

pub fn manifest() -> ProviderManifest {
    ProviderManifest::new(PROVIDER, env!("CARGO_PKG_VERSION")).kind(
        KindManifest::new(KIND, LABEL)
            .capabilities(["delegate", "inspect"])
            .attributes(["key", "column"]),
    )
}

/// The provider's runtime and what it last sent, held by [`Ctx`].
#[derive(Default)]
pub struct Provider {
    runtime: OnceLock<ProviderRuntime>,
    /// The last record sent per ticket (times and revision zeroed), so a
    /// write that changes nothing the control plane shows sends nothing.
    sent: tokio::sync::Mutex<HashMap<String, ActivityRecord>>,
}

/// The id of a ticket's activity in this engine's namespace.
pub fn ticket_activity_id(iii: &IIIClient, ticket: &Ticket) -> String {
    activity_id(&namespace(iii), PROVIDER, KIND, &ticket.id)
}

fn namespace(iii: &IIIClient) -> String {
    iii.namespace().unwrap_or_else(|| "default".to_string())
}

/* ── what a ticket is, as work ────────────────────────────────────────── */

/// The state a ticket shows as, with its reason; `None` when it is not work:
/// it was never in a running or in-review column.
pub fn work_state(
    config: &KanbanConfig,
    ticket: &Ticket,
) -> Option<(ObservedState, Option<&'static str>)> {
    let columns = &config.activity.columns;
    let active = |column: &str| columns.get(column).is_some_and(|state| state.is_active());
    let was_active =
        active(&ticket.status)
            || ticket.activity.iter().any(|entry| {
                entry.changes.iter().flatten().any(|change| {
                    change.field == "status" && change.to.as_str().is_some_and(active)
                })
            });
    if ticket.deleted_at.is_some() {
        return was_active.then_some((ObservedState::Stopped, Some(CANCELED)));
    }
    if columns.get(&ticket.status) == Some(&ColumnState::Pending) {
        return Some((ObservedState::Pending, Some(TO_DO)));
    }
    if !was_active {
        return None;
    }
    Some(match columns.get(&ticket.status) {
        Some(ColumnState::Pending) => (ObservedState::Pending, Some(TO_DO)),
        Some(ColumnState::Running) => (ObservedState::Running, None),
        Some(ColumnState::InReview) => (ObservedState::Waiting, Some(IN_REVIEW)),
        Some(ColumnState::Completed) => (ObservedState::Completed, None),
        Some(ColumnState::Canceled) => (ObservedState::Stopped, Some(CANCELED)),
        None if ticket
            .labels
            .iter()
            .any(|label| label == dispatch::UNFINISHED) =>
        {
            (ObservedState::Stopped, Some(dispatch::UNFINISHED))
        }
        None => (ObservedState::Stopped, Some(MOVED_BACK)),
    })
}

fn millis(timestamp: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(timestamp)
        .ok()
        .map(|at| at.timestamp_millis())
}

/// A harness project, as far as the mapping needs it.
#[derive(Debug, Clone, Deserialize)]
pub struct HarnessProject {
    pub id: String,
    #[serde(default)]
    pub folders: Vec<String>,
}

#[derive(Deserialize)]
struct ProjectList {
    #[serde(default)]
    projects: Vec<HarnessProject>,
}

/// The harness projects; none when the harness does not answer, which only
/// leaves tickets in "Other work".
pub async fn harness_projects(iii: &IIIClient) -> Vec<HarnessProject> {
    let request = CallRequest {
        function_id: "harness::projects::list".into(),
        payload: json!({ "version": 2 }),
        action: None,
        timeout_ms: Some(HARNESS_PROJECTS_TIMEOUT_MS),
    };
    match iii.call(request).await {
        Ok(answer) => serde_json::from_value::<ProjectList>(answer)
            .map(|list| list.projects)
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// The one harness project whose folders hold `root`; none, or more than one,
/// is no project (D47).
pub fn folder_project(projects: &[HarnessProject], root: &str) -> Option<String> {
    let mut holding = projects.iter().filter(|project| {
        project
            .folders
            .iter()
            .any(|folder| std::path::Path::new(root).starts_with(folder))
    });
    match (holding.next(), holding.next()) {
        (Some(project), None) => Some(project.id.clone()),
        _ => None,
    }
}

/// The record of a ticket, or `None` when it is not work.
pub fn record_of(
    namespace: &str,
    board: &Board,
    config: &KanbanConfig,
    projects: &[HarnessProject],
    ticket: &Ticket,
) -> Option<ActivityRecord> {
    let (state, reason) = work_state(config, ticket)?;
    let mut record = ActivityRecord::new(
        namespace,
        PROVIDER,
        KIND,
        &ticket.id,
        format!("{} · {}", ticket.key, ticket.title),
    );
    record.label = LABEL.into();
    record.capabilities = vec!["delegate".into(), "inspect".into()];
    record.observed_state = state;
    record.desired_state = if state.is_terminal() {
        DesiredState::Stopped
    } else {
        DesiredState::Running
    };
    record.health = Health::Unknown;
    record.reason = reason.map(str::to_owned);
    record.parent_id = ticket
        .parent_id
        .as_deref()
        .and_then(|parent| board.tickets.get(parent))
        .filter(|parent| work_state(config, parent).is_some())
        .map(|parent| activity_id(namespace, PROVIDER, KIND, &parent.id));
    record.context.project_id = dispatch::dispatch_root(board, &config.dispatch, ticket)
        .and_then(|root| folder_project(projects, root));
    // Whoever created the ticket: a person on the board has no origin, so `console`.
    let origin = ticket.started_from.as_deref().unwrap_or("console");
    record.context.started_from = Some(origin.to_owned());
    if origin == "kanban" {
        record.context.started_from_ref = Some(record.id.clone());
    }
    record
        .attributes
        .insert("key".into(), json!(ticket.key.clone()));
    let column = config
        .columns
        .iter()
        .find(|column| column.id == ticket.status)
        .map_or(ticket.status.as_str(), |column| column.label.as_str());
    record.attributes.insert("column".into(), json!(column));

    let updated = millis(&ticket.updated_at).unwrap_or_else(now_ms);
    let active = |column: &str| {
        config
            .activity
            .columns
            .get(column)
            .is_some_and(|state| state.is_active())
    };
    record.created_at = millis(&ticket.created_at).unwrap_or(updated);
    record.started_at =
        ticket
            .activity
            .iter()
            .find(|entry| {
                entry.changes.iter().flatten().any(|change| {
                    change.field == "status" && change.to.as_str().is_some_and(active)
                })
            })
            .and_then(|entry| millis(&entry.at))
            .or(Some(record.created_at));
    record.finished_at = state.is_terminal().then_some(updated);
    record.last_seen_at = updated;
    Some(record)
}

/// What a record shows, without the times and the revision.
fn shown(record: &ActivityRecord) -> ActivityRecord {
    ActivityRecord {
        created_at: 0,
        started_at: None,
        finished_at: None,
        last_seen_at: 0,
        revision: 0,
        instance_id: String::new(),
        ..record.clone()
    }
}

/* ── publishing ───────────────────────────────────────────────────────── */

/// Sends the record of each of these tickets, and of their published
/// subtasks (whose parent link may have just appeared), when something
/// observes the events and the record differs from the last one sent.
pub async fn publish<'a>(ctx: &Ctx, ticket_ids: impl IntoIterator<Item = &'a str>) {
    let provider = &ctx.activities;
    let Some(runtime) = provider.runtime.get() else {
        return;
    };
    let mut sent = provider.sent.lock().await;
    if !ctx.iii.is_observed(ON_CHANGED_FN) {
        // Nobody keeps what was sent: whoever observes next starts from a snapshot.
        sent.clear();
        return;
    }
    let board = match ctx.store.read().await {
        Ok(board) => board,
        Err(error) => {
            tracing::warn!(%error, "kanban activities: board read failed");
            return;
        }
    };
    let config = config_snapshot(&ctx.config);
    let namespace = namespace(&ctx.iii);
    let projects = harness_projects(&ctx.iii).await;
    let mut wanted: Vec<&Ticket> = Vec::new();
    for id in ticket_ids {
        let Some(ticket) = board.tickets.get(id) else {
            continue;
        };
        wanted.push(ticket);
        wanted.extend(
            board
                .tickets
                .values()
                .filter(|child| child.parent_id.as_deref() == Some(id)),
        );
    }
    for ticket in wanted {
        let Some(record) = record_of(&namespace, &board, &config, &projects, ticket) else {
            continue;
        };
        let fingerprint = shown(&record);
        if sent.get(&ticket.id) == Some(&fingerprint) {
            continue;
        }
        runtime.emit_upsert(record).await;
        sent.insert(ticket.id.clone(), fingerprint);
    }
}

/* ── the provider functions ───────────────────────────────────────────── */

/// Registers `kanban::activities::{snapshot, on-changed, command, inspect}`.
pub fn register(ctx: &Arc<Ctx>) {
    let snapshot_ctx = ctx.clone();
    let command_ctx = ctx.clone();
    let inspect_ctx = ctx.clone();
    let handlers = Handlers::new(move |request: iii_activity::SnapshotRequest| {
        let ctx = snapshot_ctx.clone();
        async move {
            let board = ctx.store.read().await.map_err(Error::Handler)?;
            let config = config_snapshot(&ctx.config);
            let namespace = namespace(&ctx.iii);
            let projects = harness_projects(&ctx.iii).await;
            let since = request.since_ms.unwrap_or(i64::MAX);
            let mut tickets: Vec<&Ticket> = board.tickets.values().collect();
            tickets.sort_by(|a, b| board::by_order(a, b));
            let instance = ctx
                .activities
                .runtime
                .get()
                .map(|runtime| runtime.instance_id());
            let activities = tickets
                .into_iter()
                .filter_map(|ticket| record_of(&namespace, &board, &config, &projects, ticket))
                .map(|mut record| {
                    if let Some(instance) = instance {
                        record.instance_id = instance.to_string();
                    }
                    record
                })
                .filter(|record| {
                    !record.observed_state.is_terminal()
                        || record.finished_at.is_some_and(|at| at > since)
                })
                .collect();
            Ok(SnapshotPage {
                activities,
                attention: Vec::new(),
                cursor: None,
            })
        }
    })
    .command(move |request: iii_activity::CommandRequest| {
        let ctx = command_ctx.clone();
        async move {
            Ok::<_, Error>(match request.action.as_str() {
                "delegate" => dispatch::delegate(&ctx, &request).await,
                other => CommandResponse::refused(
                    "unsupported_action",
                    &format!("A ticket can be assigned to an agent, not {other}."),
                ),
            })
        }
    })
    .inspect(move |request: iii_activity::InspectRequest| {
        let ctx = inspect_ctx.clone();
        async move {
            let board = ctx.store.read().await.map_err(Error::Handler)?;
            let config = config_snapshot(&ctx.config);
            let details = board
                .tickets
                .get(&request.external_id)
                .map(|ticket| {
                    let column = config
                        .columns
                        .iter()
                        .find(|column| column.id == ticket.status)
                        .map_or(ticket.status.as_str(), |column| column.label.as_str());
                    json!({
                        "key": ticket.key,
                        "column": column,
                        "assignee": ticket.assignee,
                    })
                })
                .unwrap_or_default();
            Ok::<_, Error>(InspectResponse { details })
        }
    });
    let runtime = ProviderRuntime::register(&ctx.iii, manifest(), handlers);
    let _ = ctx.activities.runtime.set(runtime);
}
