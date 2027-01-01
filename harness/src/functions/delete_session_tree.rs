//! Durable, fail-closed subtree deletion. The selected session is always the root.
//! Queue redelivery resumes the persisted plan; terminal turn notifications, not
//! polling, drive the wait. Tombstones deliberately survive successful deletion.

use std::collections::BTreeSet;
use std::time::Duration;

use iii_sdk::CallAction;
use iii_sdk::protocol::CallRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::state;
use crate::types::message::AgentMessage;
use crate::types::turn::CallState;

pub const DELETE_ID: &str = "harness::delete-session-tree";
pub const STATUS_ID: &str = "harness::delete-session-tree-status";
pub const RUN_ID: &str = "harness::delete-session-tree-run";
pub const QUEUE: &str = "harness-session-deletion";
pub const OPERATIONS: &str = "harness_deletion";
pub const GUARDS: &str = "harness_deletion_guard";
pub const DISPATCHES: &str = "harness_deletion_dispatch";
const DEADLINE_MS: i64 = 120_000;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
// Like other function inputs, tolerate metadata injected by the engine
// (notably _caller_worker_id). Domain identifiers remain required.
pub struct DeleteRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
// Shared by the status RPC and the queue runner, both engine-dispatched.
pub struct StatusRequest {
    pub operation_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeletionStatus {
    Deleting,
    Completed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub operation_id: String,
    /// Initial attempt is 1; only an explicit failed-operation retry increments it.
    #[schemars(range(min = 1))]
    #[serde(deserialize_with = "deserialize_attempt")]
    pub attempt: u32,
    pub session_id: String,
    pub status: DeletionStatus,
    pub deleted_session_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Operation {
    #[serde(deserialize_with = "stored_snapshot")]
    snapshot: Snapshot,
    deadline: i64,
    /// Persisted before any destructive action, including parent identity.
    members: Vec<String>,
    parent: Option<String>,
    name: String,
    planned: bool,
    notified: bool,
    /// Not a person's wish but a copy that isn't ready ([`reserve`]): nobody
    /// asks again when it fails.
    #[serde(default)]
    given_up: bool,
}

// Storage-only migration: pre-review operations are attempt 1. The public
// Snapshot schema/deserializer still REQUIRES attempt on all wire responses.
fn stored_snapshot<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Snapshot, D::Error> {
    let mut value = Value::deserialize(deserializer)?;
    if let Some(object) = value.as_object_mut() {
        object.entry("attempt").or_insert(json!(1));
    }
    serde_json::from_value(value).map_err(serde::de::Error::custom)
}

fn deserialize_attempt<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let attempt = u32::deserialize(deserializer)?;
    if attempt == 0 {
        return Err(serde::de::Error::custom(
            "deletion attempt must be at least 1",
        ));
    }
    Ok(attempt)
}

impl Operation {
    fn of(session_id: &str) -> Self {
        Self {
            snapshot: Snapshot {
                operation_id: operation_id(session_id),
                attempt: 1,
                session_id: session_id.to_string(),
                status: DeletionStatus::Deleting,
                deleted_session_ids: Vec::new(),
                error: None,
            },
            deadline: AgentMessage::now_ms() + DEADLINE_MS,
            members: Vec::new(),
            parent: None,
            name: session_id.to_string(),
            planned: false,
            notified: false,
            given_up: false,
        }
    }
}

fn failure(message: impl Into<String>) -> HarnessError {
    HarnessError::InvalidRequest(message.into())
}

fn operation_id(session_id: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("delete_{:x}", Sha256::digest(session_id.as_bytes()))
}

async fn load(deps: &Deps, id: &str) -> Result<Option<Operation>, HarnessError> {
    let value = state::state_get(
        &deps.iii,
        OPERATIONS,
        id,
        deps.cfg().await.session_timeout_ms,
    )
    .await?;
    if value.is_null() {
        return Ok(None);
    }
    serde_json::from_value(value)
        .map(Some)
        .map_err(|e| HarnessError::State(e.to_string()))
}

async fn save(deps: &Deps, operation: &Operation) -> Result<(), HarnessError> {
    state::state_set(
        &deps.iii,
        OPERATIONS,
        &operation.snapshot.operation_id,
        serde_json::to_value(operation).map_err(|e| HarnessError::State(e.to_string()))?,
        deps.cfg().await.session_timeout_ms,
    )
    .await
}

pub async fn status(deps: &Deps, req: StatusRequest) -> Result<Option<Snapshot>, HarnessError> {
    Ok(load(deps, &req.operation_id).await?.map(|op| op.snapshot))
}

/// The deletion owner tombstoning `session_id` or one of its durable
/// ancestors, for regular session work (steps, dispatch, send, spawn, notification).
/// A "live" answer is memoized per session until this process writes or
/// releases any tombstone (see [`crate::liveness`]); an owner is always read
/// from state.
pub(crate) async fn guard_owner(
    deps: &Deps,
    session_id: &str,
) -> Result<Option<String>, HarnessError> {
    if deps.liveness.is_live(session_id) {
        return Ok(None);
    }
    let stamp = deps.liveness.stamp();
    let owner = guard_owner_uncached(deps, session_id).await?;
    if owner.is_none() {
        deps.liveness.remember_live(session_id, stamp);
    }
    Ok(owner)
}

/// Check the durable ancestry, so a not-yet-enumerated descendant is already
/// barred by its root's tombstone. Metadata errors fail closed. Deletion's own
/// conflict and parent checks call this authoritative walk directly.
async fn guard_owner_uncached(
    deps: &Deps,
    session_id: &str,
) -> Result<Option<String>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let session = deps.session().await;
    let mut current = Some(session_id.to_string());
    let mut seen = BTreeSet::new();
    while let Some(id) = current {
        if !seen.insert(id.clone()) {
            return Err(failure(
                "cyclic session ancestry; refusing lifecycle mutation",
            ));
        }
        let guard = state::state_get(&deps.iii, GUARDS, &id, timeout).await?;
        if !guard.is_null() {
            return guard
                .as_str()
                .map(|id| Some(id.to_string()))
                .ok_or_else(|| failure("malformed deletion tombstone"));
        }
        current = session.metadata_of(&id).await?.and_then(|m| {
            m.get("parent_session_id")
                .and_then(Value::as_str)
                .map(str::to_string)
        });
    }
    Ok(None)
}

/// Whether nothing holds `session_id` any more: it is ready and not being deleted.
pub(crate) async fn is_free(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    Ok(guard_owner(deps, session_id).await?.is_none())
}

pub(crate) async fn ensure_live(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    if let Some(owner) = guard_owner(deps, session_id).await? {
        return Err(failure(format!(
            "session {session_id} is tombstoned by {owner}"
        )));
    }
    Ok(())
}

async fn enqueue(deps: &Deps, id: &str) -> Result<(), HarnessError> {
    deps.iii
        .call(CallRequest {
            function_id: RUN_ID.into(),
            payload: json!({"operation_id": id}),
            action: Some(CallAction::Enqueue {
                queue: QUEUE.into(),
            }),
            timeout_ms: Some(deps.cfg().await.session_timeout_ms),
        })
        .await
        .map(|_| ())
        .map_err(|e| HarnessError::Dependency(format!("enqueue deletion: {e}")))
}

pub async fn handle(deps: &Deps, req: DeleteRequest) -> Result<Snapshot, HarnessError> {
    if req.session_id.trim().is_empty() {
        return Err(failure("session_id must not be empty"));
    }
    // A copy that is being made is deleted when it is ready, not while its
    // reservation would pass for this deletion.
    let _ = crate::side_chat::until_ready(deps, &req.session_id).await;
    let id = operation_id(&req.session_id);
    // A pending/completed read must not wait behind the cancellation lifetime.
    // It never writes state. A retry/first acceptance re-reads under the SAME
    // lock as run, so an old runner cannot overwrite a newer attempt.
    if let Some(op) = load(deps, &id).await?
        && op.snapshot.status != DeletionStatus::Failed
    {
        if op.snapshot.status == DeletionStatus::Deleting {
            enqueue(deps, &id).await?;
        }
        return Ok(op.snapshot);
    }
    let _lock = deps.deletion_commands.guard(&id).await;
    let mut op = match load(deps, &id).await? {
        Some(op) if op.snapshot.status != DeletionStatus::Failed => {
            // An acceptance lost between state and enqueue is repaired by a
            // repeated command (and by startup recovery), with the same id.
            if op.snapshot.status == DeletionStatus::Deleting {
                enqueue(deps, &id).await?;
            }
            return Ok(op.snapshot);
        }
        Some(mut op) => {
            op.snapshot.attempt = op
                .snapshot
                .attempt
                .checked_add(1)
                .ok_or_else(|| failure("deletion attempt counter exhausted"))?;
            op.snapshot.status = DeletionStatus::Deleting;
            op.snapshot.error = None;
            op.deadline = AgentMessage::now_ms() + DEADLINE_MS;
            op
        }
        None => Operation::of(&req.session_id),
    };
    // Save before admission is closed: recovery can finish a partial guard write.
    save(deps, &op).await?;
    let admission = deps.topology.lock().await;
    let reserve = reserve_root(deps, &op).await;
    drop(admission);
    let accepted = match reserve {
        Ok(()) => enqueue(deps, &id).await,
        Err(e) => Err(e),
    };
    if let Err(error) = accepted {
        op.snapshot.status = DeletionStatus::Failed;
        op.snapshot.error = Some(error.to_string());
        save(deps, &op).await?;
        deps.deletion_events.emit(&op.snapshot).await?;
    }
    Ok(op.snapshot)
}

/// A copy that is about to be made: until [`release`] it takes no message, also
/// after a restart, whose [`recover`] then deletes it. It is nobody's sub-agent
/// and has none, whatever its copied metadata says, so its plan is the copy
/// alone.
pub(crate) async fn reserve(deps: &Deps, copy: &str) -> Result<(), HarnessError> {
    let op = Operation {
        members: vec![copy.to_string()],
        planned: true,
        given_up: true,
        ..Operation::of(copy)
    };
    claim_guard(deps, copy, &op.snapshot.operation_id).await?;
    save(deps, &op).await
}

/// The copy is ready, or gone. The plan goes first: a restart in between must
/// not delete a copy somebody writes in.
pub(crate) async fn release(deps: &Deps, copy: &str) -> Result<(), HarnessError> {
    let id = operation_id(copy);
    let timeout = deps.cfg().await.session_timeout_ms;
    state::state_delete(&deps.iii, OPERATIONS, &id, timeout).await?;
    release_guard(deps, copy, &id).await
}

/// The copy is not ready and could not be deleted: its deletion is tried again
/// now, at each start of the harness, and when a person deletes it.
pub(crate) async fn give_up(deps: &Deps, copy: &str) -> Result<(), HarnessError> {
    reserve(deps, copy).await?;
    enqueue(deps, &operation_id(copy)).await
}

/// Whether `guard` on `id` is only that of a copy that isn't ready: it gives way
/// to the deletion of the chat it hangs on.
async fn gives_way(deps: &Deps, id: &str, guard: &Value) -> Result<bool, HarnessError> {
    let own = operation_id(id);
    Ok(guard == own.as_str() && load(deps, &own).await?.is_some_and(|op| op.given_up))
}

/// Whose deletion `id` is in, when that keeps `ours` from it.
async fn other_owner(deps: &Deps, id: &str, ours: &str) -> Result<Option<Value>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let guard = state::state_get(&deps.iii, GUARDS, id, timeout).await?;
    let free = guard.is_null() || guard == ours || gives_way(deps, id, &guard).await?;
    Ok((!free).then_some(guard))
}

/// Claim only an absent guard, our own, or one that [`gives_way`]. Never
/// overwrite another owner, even when recovering a plan whose descendant guards
/// were partly written.
async fn claim_guard(deps: &Deps, session_id: &str, owner: &str) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let mut held = None;
    loop {
        let expected = held.clone();
        let current = state::cas_value(
            &deps.iii,
            GUARDS,
            session_id,
            expected,
            json!(owner),
            timeout,
        )
        .await;
        // Swapped, refused or unknown, a tombstone may now exist: no memoized
        // "live" answer survives the write (see `crate::liveness`).
        deps.liveness.invalidate();
        match current? {
            None if held.is_none() => return Ok(()),
            // Taken over: its own plan is done with.
            None => {
                return state::state_delete(
                    &deps.iii,
                    OPERATIONS,
                    &operation_id(session_id),
                    timeout,
                )
                .await;
            }
            Some(value) if value.as_str() == Some(owner) => return Ok(()),
            Some(value) if held.is_none() && gives_way(deps, session_id, &value).await? => {
                held = Some(value);
            }
            Some(value) => {
                return Err(failure(format!(
                    "overlapping deletion of {session_id}: {value}"
                )));
            }
        }
    }
}

async fn release_guard(deps: &Deps, session_id: &str, owner: &str) -> Result<(), HarnessError> {
    // A stale rollback cannot erase a replacement owner's reservation.
    let released = state::cas_value(
        &deps.iii,
        GUARDS,
        session_id,
        Some(json!(owner)),
        Value::Null,
        deps.cfg().await.session_timeout_ms,
    )
    .await;
    // Like every guard mutation, invalidate whether or not it applied.
    deps.liveness.invalidate();
    released?;
    Ok(())
}

/// Repair the old inverse-overlap bug only when this operation ALREADY owns
/// its root and the ancestor has not planned/cancelled/deleted anything. The
/// ancestor will revalidate before claiming again; do not mutate its snapshot
/// under another operation's lock. Called only while holding topology.
async fn release_unplanned_ancestors(deps: &Deps, op: &Operation) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let root_guard = state::state_get(&deps.iii, GUARDS, &op.snapshot.session_id, timeout).await?;
    if root_guard.as_str() != Some(&op.snapshot.operation_id) {
        return Ok(());
    }
    let session = deps.session().await;
    let mut current = op.snapshot.session_id.clone();
    let mut seen = BTreeSet::from([current.clone()]);
    while let Some(parent) = session.metadata_of(&current).await?.and_then(|m| {
        m.get("parent_session_id")
            .and_then(Value::as_str)
            .map(str::to_string)
    }) {
        if !seen.insert(parent.clone()) {
            return Err(failure("cyclic session ancestry"));
        }
        let guard = state::state_get(&deps.iii, GUARDS, &parent, timeout).await?;
        if let Some(owner) = guard
            .as_str()
            .filter(|owner| *owner != op.snapshot.operation_id)
            && let Some(ancestor) = load(deps, owner).await?
            && !ancestor.planned
            && ancestor.snapshot.session_id == parent
        {
            release_guard(deps, &parent, owner).await?;
        }
        current = parent;
    }
    Ok(())
}

/// Bidirectional conflict check BEFORE a root tombstone. The lock order is
/// operation -> topology; regular session work never acquires an operation lock.
/// Planned members supplement the live tree on partial-delete recovery. An
/// attempt refused before it planned never owned its candidates (P29): they
/// are left out, or a side chat's tombstone, kept once its own deletion
/// completed, would refuse every retry of its conversation's deletion.
async fn reserve_root(deps: &Deps, op: &Operation) -> Result<(), HarnessError> {
    release_unplanned_ancestors(deps, op).await?;
    let mut conflict = guard_owner_uncached(deps, &op.snapshot.session_id)
        .await?
        .filter(|owner| owner != &op.snapshot.operation_id);
    if conflict.is_none() {
        let tree = super::session_tree::collect(deps, &op.snapshot.session_id).await?;
        if !tree.complete && !tree.sessions.is_empty() {
            return Err(failure("incomplete durable session tree"));
        }
        let ids: BTreeSet<_> = tree
            .sessions
            .into_iter()
            .map(|node| node.session_id)
            .chain(op.members.iter().filter(|_| op.planned).cloned())
            .collect();
        for id in ids {
            let other = other_owner(deps, &id, &op.snapshot.operation_id).await?;
            if let Some(guard) = other {
                conflict = Some(format!("{id}: {guard}"));
                break;
            }
        }
    }
    if let Some(conflict) = conflict {
        // Before planning, our only possible write is the root reservation.
        // A rejected ancestor must not stop its own work or surviving siblings.
        if !op.planned {
            release_guard(deps, &op.snapshot.session_id, &op.snapshot.operation_id).await?;
        }
        return Err(failure(format!("overlapping deletion owned by {conflict}")));
    }
    claim_guard(deps, &op.snapshot.session_id, &op.snapshot.operation_id).await
}

/// Startup recovery is a single durable scan, never a polling loop. The queue
/// also redelivers a job interrupted by a worker/engine restart.
///
/// Bad data must not become a boot outage: each row is decoded on its own and
/// a malformed one (including a stored `attempt: 0`) is logged and skipped.
/// Its guards stay in place, so the affected subtree remains fail-closed. An
/// enqueue failure is logged too; a repeated delete command re-enqueues.
pub async fn recover(deps: &Deps) -> Result<(), HarnessError> {
    let rows =
        state::list_values::<Value>(&deps.iii, OPERATIONS, deps.cfg().await.session_timeout_ms)
            .await?;
    for row in rows {
        // The storage key is the operation id; `state::list` returns values only.
        let key = row
            .pointer("/snapshot/operation_id")
            .and_then(Value::as_str)
            .unwrap_or("<unknown>")
            .to_string();
        let op = match serde_json::from_value::<Operation>(row) {
            Ok(op) => op,
            Err(error) => {
                tracing::error!(
                    operation_id = %key,
                    %error,
                    "skipping malformed session deletion during recovery; its guards remain"
                );
                continue;
            }
        };
        let again = if op.given_up {
            recover_copy(deps, &op.snapshot).await
        } else if op.snapshot.status == DeletionStatus::Deleting {
            enqueue(deps, &op.snapshot.operation_id).await
        } else {
            Ok(())
        };
        if let Err(error) = again {
            tracing::warn!(
                operation_id = %op.snapshot.operation_id,
                %error,
                "could not re-enqueue session deletion during recovery"
            );
        }
    }
    Ok(())
}

/// A copy an earlier run of the harness left unfinished, or one that came after
/// its deletion. Not one that is being made now, or got ready since the rows
/// were read.
async fn recover_copy(deps: &Deps, left: &Snapshot) -> Result<(), HarnessError> {
    let id = &left.session_id;
    if crate::side_chat::is_unready(deps, id) || load(deps, &left.operation_id).await?.is_none() {
        return Ok(());
    }
    if left.status == DeletionStatus::Completed && !deps.session().await.exists(id).await? {
        return Ok(());
    }
    give_up(deps, id).await
}

pub async fn run(deps: &Deps, req: StatusRequest) -> Result<Option<Snapshot>, HarnessError> {
    let _lock = deps.deletion_commands.guard(&req.operation_id).await;
    let Some(mut op) = load(deps, &req.operation_id).await? else {
        return Ok(None);
    };
    if op.snapshot.status != DeletionStatus::Deleting {
        deps.deletion_events.emit(&op.snapshot).await?;
        return Ok(Some(op.snapshot));
    }
    let remaining = op.deadline.saturating_sub(AgentMessage::now_ms()).max(0) as u64;
    let prepared =
        tokio::time::timeout(Duration::from_millis(remaining), prepare(deps, &mut op)).await;
    let result = match prepared {
        Ok(Ok(())) => erase(deps, &mut op).await,
        Ok(Err(e)) => Err(e),
        Err(_) => Err(failure(
            "deletion deadline expired; unconfirmed sessions and data retained",
        )),
    };
    match result {
        Ok(()) => {
            op.snapshot.status = DeletionStatus::Completed;
            op.snapshot.error = None;
        }
        Err(e) => {
            op.snapshot.status = DeletionStatus::Failed;
            op.snapshot.error = Some(e.to_string());
        }
    }
    save(deps, &op).await?;
    deps.deletion_events.emit(&op.snapshot).await?;
    Ok(Some(op.snapshot))
}

async fn prepare(deps: &Deps, op: &mut Operation) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    // Only creation/append admission holds topology, never a running function call or
    // a wait on the session lock. Existing spawns finish their metadata write
    // before this enumeration; subsequent spawns see the ancestor guard.
    let topology = deps.topology.lock().await;
    reserve_root(deps, op).await?;
    if !op.planned {
        let session = deps.session().await;
        let metadata = session.metadata_of(&op.snapshot.session_id).await?;
        let tree = super::session_tree::collect(deps, &op.snapshot.session_id).await?;
        if metadata.is_some() && !tree.complete {
            return Err(failure("incomplete durable session tree"));
        }
        let members = tree.sessions.into_iter().map(|n| n.session_id).collect();
        // A conversation's side chats go with it (chat-projects §2.2). They
        // become the operation's members only once validated below: a
        // refused attempt records no members it does not own (P29).
        let members = with_side_chats(deps, members).await?;
        op.parent = metadata
            .as_ref()
            .and_then(|m| m.get("parent_session_id"))
            .and_then(Value::as_str)
            .map(str::to_string);
        op.name = metadata
            .as_ref()
            .and_then(|m| m.get("display"))
            .and_then(|d| d.get("name"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .or(session.turn_hints(&op.snapshot.session_id).await.title)
            .unwrap_or_else(|| op.snapshot.session_id.clone());
        // Validate the whole set before claiming descendants: overlapping
        // operations fail observably rather than erase or notify twice.
        for id in &members {
            if let Some(guard) = other_owner(deps, id, &op.snapshot.operation_id).await? {
                return Err(failure(format!("overlapping deletion of {id}: {guard}")));
            }
        }
        op.members = members;
        op.planned = true;
        save(deps, op).await?;
    }
    for id in &op.members {
        claim_guard(deps, id, &op.snapshot.operation_id).await?;
    }
    drop(topology);

    // Signal EVERY member first, even when the selected root is terminal.
    // Never interpret a stop acknowledgement as terminality. A member another
    // harness runs (a sub-agent there, chat-harnesses H32) is told to stop
    // too; its record goes, and its agent is cancelled again, when the
    // session is deleted (`ext_turn::forget`).
    for id in &op.members {
        let stop = super::stop::StopRequest {
            session_id: id.clone(),
            ..Default::default()
        };
        if let Err(error) = super::ext_turn::stop(deps, &stop, None).await {
            tracing::warn!(session_id = %id, %error, "could not stop a foreign member before its deletion");
        }
    }
    let mut records = Vec::new();
    for id in &op.members {
        if let Some(record) = state::get_turn_unhydrated(&deps.iii, id, timeout).await? {
            if !record.status.is_terminal() {
                deps.cancels.fire(&record.turn_id);
            }
            records.push(record);
        }
    }
    let mut cancellation_errors = Vec::new();
    for record in &records {
        if !record.status.is_terminal() {
            // Stricter than `harness::stop`: an unconfirmed stop (router abort
            // failure, unknown external pending work) fails the deletion.
            match super::stop::stop_one(
                deps,
                super::stop::StopRequest {
                    session_id: record.session_id.clone(),
                    turn_id: Some(record.turn_id.clone()),
                    ..Default::default()
                },
            )
            .await
            {
                Ok(outcome) => cancellation_errors.extend(
                    outcome
                        .unconfirmed
                        .into_iter()
                        .map(|reason| format!("{}: {reason}", record.session_id)),
                ),
                Err(error) => cancellation_errors.push(error.to_string()),
            }
        }
    }
    if !cancellation_errors.is_empty() {
        return Err(failure(cancellation_errors.join("; ")));
    }
    loop {
        // Register the waiter before reading terminal state: covers completion racing the read.
        let notified = deps.deletion_changed.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let mut terminal = true;
        for id in &op.members {
            let _activity = deps.turn_activity.guard(id).await;
            let _lock = deps.locks.guard(id).await;
            if let Some(record) = state::get_turn_unhydrated(&deps.iii, id, timeout).await? {
                if !record.status.is_terminal() {
                    terminal = false;
                }
                if record
                    .calls
                    .values()
                    .any(|c| c.state == CallState::Dispatched)
                {
                    return Err(failure(format!(
                        "{id} has a function call with unknown completion; data retained"
                    )));
                }
            }
        }
        let witnesses =
            state::list_values::<DispatchWitness>(&deps.iii, DISPATCHES, timeout).await?;
        if witnesses.iter().any(|w| op.members.contains(&w.session_id)) {
            terminal = false;
        }
        if terminal {
            break;
        }
        notified.await;
    }
    Ok(())
}

async fn erase(deps: &Deps, op: &mut Operation) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    if !op.notified {
        if let Some(parent) = op
            .parent
            .as_deref()
            .filter(|p| !op.members.iter().any(|id| id == p))
        {
            notify_parent(deps, parent, op).await?;
        }
        op.notified = true;
        save(deps, op).await?;
    }
    // Children first: a partial failure leaves the surviving root metadata
    // available, and the saved plan retains already-deleted members for retry.
    for id in op.members.clone().into_iter().rev() {
        if AgentMessage::now_ms() >= op.deadline {
            return Err(failure(
                "deletion cleanup deadline expired; remaining data retained",
            ));
        }
        if op.snapshot.deleted_session_ids.contains(&id) {
            continue;
        }
        let _activity = deps.turn_activity.guard(&id).await;
        let _lock = deps.locks.guard(&id).await;
        // Admission barrier only: the subtree's guards are already claimed, so
        // any send, spawn or binding that takes the topology lock from here on
        // is refused. Holding it across cleanup and session::delete would
        // stall every topology writer in the process for those RPCs.
        drop(deps.topology.lock().await);
        if let Some(record) = state::get_turn_unhydrated(&deps.iii, &id, timeout).await?
            && !record.status.is_terminal()
        {
            return Err(failure(format!("{id} became nonterminal; refusing erase")));
        }
        cleanup(deps, &id).await?;
        let response = deps
            .iii
            .call(CallRequest {
                function_id: "session::delete".into(),
                payload: json!({"session_id": id}),
                action: None,
                timeout_ms: Some(timeout),
            })
            .await
            .map_err(|e| HarnessError::Dependency(format!("session::delete {id}: {e}")))?;
        #[derive(Deserialize)]
        struct DeleteAck {
            deleted: bool,
        }
        let ack: DeleteAck = serde_json::from_value(response).map_err(|e| {
            HarnessError::Dependency(format!(
                "session::delete {id}: malformed acknowledgement: {e}"
            ))
        })?;
        // false is a legitimate replay after a lost delete acknowledgement,
        // but only absence proves it. Also reject a contradictory true reply.
        if deps.session().await.exists(&id).await? {
            return Err(failure(format!(
                "session::delete {id} returned deleted={} but the session still exists",
                ack.deleted
            )));
        }
        state::delete_turn(&deps.iii, &id, timeout).await?;
        // After the turn: while one can run, what judges its calls is there.
        crate::side_chat::consult::delete(deps, &id).await?;
        crate::limits::forget(deps, &id).await?;
        crate::said::forget(deps, &id).await?;
        op.snapshot.deleted_session_ids.push(id);
        save(deps, op).await?;
    }
    Ok(())
}

async fn cleanup(deps: &Deps, id: &str) -> Result<(), HarnessError> {
    deps.hooks.dispose_session(id).await;
    let timeout = deps.cfg().await.session_timeout_ms;
    let store = deps.bindings().await;
    for binding in
        state::list_values::<crate::bindings::Binding>(&deps.iii, state::BINDING_SCOPE, timeout)
            .await?
            .into_iter()
            .filter(|binding| binding.owner.session_id == id)
    {
        if binding.observer_id.is_some()
            && !crate::bindings::dispose_observer(deps, &binding.id).await
        {
            return Err(failure(format!(
                "failed to dispose observer {}",
                binding.id
            )));
        }
        store.delete(&binding.id).await?;
    }
    // Retiring a binding can leave its capacity index after an interrupted
    // acknowledgement. Clear it explicitly rather than silently keeping it.
    state::cas_value(
        &deps.iii,
        state::BINDING_OWNER_SCOPE,
        id,
        Some(state::state_get(&deps.iii, state::BINDING_OWNER_SCOPE, id, timeout).await?),
        Value::Null,
        timeout,
    )
    .await?
    .map_or(Ok(()), |_| {
        Err(failure("binding owner index changed during deletion"))
    })?;
    for row in state::list_queued(&deps.iii, id, timeout).await? {
        state::delete_queued(&deps.iii, id, &row.id, timeout).await?;
    }
    crate::hooks::recall::purge(deps, id).await;
    crate::filesystem_grants::purge(&deps.iii, id, timeout).await?;
    crate::budget::purge(deps, id, timeout).await?;
    crate::context_snapshot::delete(&deps.iii, id, timeout).await?;
    crate::todo::delete(&deps.iii, id, timeout).await?;
    crate::ask_settlement::purge(deps, id, timeout).await?;
    crate::ask_store::purge(deps, id).await?;
    crate::chat_key::end(deps, id).await?;
    crate::side_chat::delete_lock(deps, id).await?;
    crate::file_ledger::forget(deps, id, timeout).await?;
    deps.context_items.forget(id);
    deps.context_widgets.forget(id);
    // Approval owns its data. Its existing purge is best effort; explicitly
    // read the inbox afterwards so a failed purge cannot be reported completed.
    // No approval gate on this stack: nothing of it to purge (as the
    // `function_not_found` arm below), and no engine error for the call.
    if deps
        .function_known_absent("approval::on-session-deleted")
        .await
    {
        return Ok(());
    }
    let purge = deps
        .iii
        .call(CallRequest {
            function_id: "approval::on-session-deleted".into(),
            payload: approval_purge_payload(id),
            action: None,
            timeout_ms: Some(timeout),
        })
        .await;
    match purge {
        Err(iii_sdk::Error::Remote { code, .. })
            if code.eq_ignore_ascii_case("function_not_found") => {}
        Err(e) => {
            return Err(HarnessError::Dependency(format!(
                "approval cleanup {id}: {e}"
            )));
        }
        Ok(_) => {
            let pending = deps
                .iii
                .call(CallRequest {
                    function_id: "approval::list-pending".into(),
                    payload: json!({"session_id": id, "limit": 1}),
                    action: None,
                    timeout_ms: Some(timeout),
                })
                .await
                .map_err(|e| HarnessError::Dependency(format!("approval verification: {e}")))?;
            if !pending
                .get("pending")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
            {
                return Err(failure(format!("approval cleanup not confirmed for {id}")));
            }
            let settings = deps
                .iii
                .call(CallRequest {
                    function_id: "approval::get-settings".into(),
                    payload: json!({"session_id":id}),
                    action: None,
                    timeout_ms: Some(timeout),
                })
                .await
                .map_err(|e| {
                    HarnessError::Dependency(format!("approval settings verification: {e}"))
                })?;
            if settings.get("source").and_then(Value::as_str) != Some("defaults") {
                return Err(failure(format!(
                    "approval settings cleanup not confirmed for {id}"
                )));
            }
        }
    }
    Ok(())
}

/// What `approval::on-session-deleted` is called with (P14). Since Observe v2
/// it is an observer target of `session::on-deleted` and reads the
/// `Observed` envelope its observer delivers (approval-gate 1.1.7:
/// `observer_id`, `activation_id`, `function_id`, `invocation_id`,
/// `status`, `started_at_ms`, `duration_ms` required, the event in
/// `output`); a gate from before reads the bare event. This payload is both:
/// the envelope of a successful `session::on-deleted` whose output is the
/// event, with the event's `session_id` beside it, which neither shape
/// rejects (neither denies unknown fields).
pub(crate) fn approval_purge_payload(session_id: &str) -> Value {
    json!({
        "observer_id": "harness::delete-session-tree",
        "activation_id": format!("harness-delete-{session_id}"),
        "function_id": "session::on-deleted",
        "invocation_id": format!("harness-delete-{session_id}"),
        "status": "success",
        "started_at_ms": AgentMessage::now_ms().max(0),
        "duration_ms": 0.0,
        "output": { "session_id": session_id },
        "session_id": session_id,
    })
}

/// The sessions to delete with `members`: each session whose `side_chat_of`
/// names one of them, with its own subtree, and theirs in turn. They come
/// after `members`, so the erase (children first, from the end) deletes them
/// before the conversation they belong to.
async fn with_side_chats(
    deps: &Deps,
    mut members: Vec<String>,
) -> Result<Vec<String>, HarnessError> {
    use futures_util::{StreamExt, stream};
    let session = deps.session().await;
    let mut seen: BTreeSet<String> = members.iter().cloned().collect();
    let mut next = 0;
    while next < members.len() {
        let level: Vec<String> = members[next..].to_vec();
        next = members.len();
        let listed = stream::iter(level.into_iter().map(|id| {
            let session = session.clone();
            async move { crate::side_chat::side_chats_of(&session, &id).await }
        }))
        .buffered(16)
        .collect::<Vec<_>>()
        .await;
        for side_chats in listed {
            for side_chat in side_chats? {
                if seen.contains(&side_chat.session_id) {
                    continue;
                }
                let tree = super::session_tree::collect(deps, &side_chat.session_id).await?;
                if !tree.complete && !tree.sessions.is_empty() {
                    return Err(failure(format!(
                        "incomplete durable session tree of side chat {}",
                        side_chat.session_id
                    )));
                }
                for node in tree.sessions {
                    if seen.insert(node.session_id.clone()) {
                        members.push(node.session_id);
                    }
                }
            }
        }
    }
    Ok(members)
}

fn notification(op: &Operation) -> String {
    format!(
        "User-requested cancellation and deletion of session {} ({}) and its subtree: {}. All turns have stopped; these sessions are being deleted. Do not await their results and do not recreate them automatically. Your history, execution and other children are preserved. Operation: {}.",
        op.name,
        op.snapshot.session_id,
        op.members.join(", "),
        op.snapshot.operation_id
    )
}

async fn notify_parent(deps: &Deps, parent: &str, op: &Operation) -> Result<(), HarnessError> {
    let cfg = deps.cfg().await;
    let topology = deps.topology.lock().await;
    if guard_owner_uncached(deps, parent).await?.is_some()
        || !deps.session().await.exists(parent).await?
    {
        return Ok(());
    }
    let Some(record) = state::get_turn(&deps.iii, parent, cfg.session_timeout_ms).await? else {
        return Err(failure(format!(
            "surviving parent {parent} has no model/options for notification"
        )));
    };
    let entry_id = format!("e_{}_parent", op.snapshot.operation_id);
    if deps
        .session()
        .await
        .messages_strict(parent)
        .await?
        .iter()
        .any(|entry| entry.entry_id == entry_id)
    {
        return Ok(());
    }
    // Always queue first. Only a running/seeded turn drains the deterministic
    // entry into history, so a crash cannot append a notice with no consumer.
    let row = state::QueuedMessage {
        id: entry_id.clone(),
        session_id: parent.into(),
        entry_id: entry_id.clone(),
        message: AgentMessage::user_text(notification(op)),
        origin: Some(json!({"deletion_operation_id": op.snapshot.operation_id})),
        sender: None,
        channel: Some(crate::functions::send::DeliveryChannel::Notification),
        written_at: None,
        turn_opts: None,
        voice: None,
        queued_at: AgentMessage::now_ms(),
    };
    state::enqueue_message(&deps.iii, &row, cfg.session_timeout_ms).await?;
    drop(topology);
    let latest = state::get_turn(&deps.iii, parent, cfg.session_timeout_ms).await?;
    if latest.as_ref().is_some_and(|r| !r.status.is_terminal()) {
        // The active parent keeps its execution and consumes the durable queue.
        // Do not wait behind its in-flight function calls merely to park a notification.
        if let Some(latest) =
            latest.filter(|r| r.status != crate::types::turn::TurnStatus::AwaitingFunctions)
        {
            crate::turn_loop::enqueue_step(
                &deps.iii,
                parent,
                &latest.turn_id,
                latest.step,
                latest.message_preview.as_deref(),
                latest.depth,
            )
            .await?;
        }
    } else {
        let _lock = deps.locks.guard(parent).await;
        let _topology = deps.topology.lock().await;
        if guard_owner_uncached(deps, parent).await?.is_some()
            || !deps.session().await.exists(parent).await?
        {
            return Ok(());
        }
        // The finalizer might already have drained and reseeded the parent.
        let latest = state::get_turn(&deps.iii, parent, cfg.session_timeout_ms).await?;
        if latest.as_ref().is_some_and(|r| r.status.is_terminal())
            && !deps
                .session()
                .await
                .messages_strict(parent)
                .await?
                .iter()
                .any(|entry| entry.entry_id == entry_id)
        {
            let prior = latest.as_ref().unwrap_or(&record);
            super::send::seed_new(
                deps,
                &cfg,
                parent,
                prior.options.clone(),
                Some(prior),
                super::send::Opening {
                    preview: Some("User cancelled a child subtree".into()),
                    ..Default::default()
                },
                &super::send::TurnLineage::continuing(prior),
            )
            .await?;
        }
    }
    deps.events
        .emit_queued(parent, &entry_id, row.queued_at)
        .await;
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct DispatchWitness {
    pub session_id: String,
    pub function_id: String,
}

/// Must be persisted before dispatch; cleared only on a confirmed reply.
///
/// No process-wide lock: the witness is written BEFORE the tombstone check.
/// Deletion claims its guards first and lists witnesses only afterwards, so
/// with both sides writing before they read, either this check sees the
/// tombstone or deletion's scan sees this witness and waits for its reply.
/// The check itself is usually answered by [`crate::liveness`], leaving one
/// CAS to write the witness and one to clear it as all a live dispatch adds.
pub(crate) async fn begin_dispatch(
    deps: &Deps,
    session_id: &str,
    function_id: &str,
) -> Result<DispatchTicket, HarnessError> {
    let ticket = DispatchTicket {
        id: uuid::Uuid::new_v4().to_string(),
        witness: json!(DispatchWitness {
            session_id: session_id.into(),
            function_id: function_id.into(),
        }),
    };
    // The key is fresh, so one CAS from absent writes it: no read-then-swap.
    if let Some(current) = state::cas_value(
        &deps.iii,
        DISPATCHES,
        &ticket.id,
        None,
        ticket.witness.clone(),
        deps.cfg().await.session_timeout_ms,
    )
    .await?
    {
        return Err(failure(format!(
            "dispatch witness {} already present: {current}",
            ticket.id
        )));
    }
    if let Err(refused) = ensure_live(deps, session_id).await {
        // Nothing was dispatched: withdraw the witness so a waiting deletion
        // is not held by a call that never started. A failed withdrawal leaves
        // it in place, which only keeps that deletion fail-closed.
        if let Err(error) = end_dispatch(deps, &ticket).await {
            tracing::warn!(
                session_id,
                function_id,
                %error,
                "could not withdraw the witness of a refused dispatch"
            );
        }
        return Err(refused);
    }
    Ok(ticket)
}

/// A persisted dispatch witness: its key and the exact value written, so it
/// is cleared by one CAS from that value.
pub(crate) struct DispatchTicket {
    id: String,
    witness: Value,
}

pub(crate) async fn end_dispatch(deps: &Deps, ticket: &DispatchTicket) -> Result<(), HarnessError> {
    match state::cas_value(
        &deps.iii,
        DISPATCHES,
        &ticket.id,
        Some(ticket.witness.clone()),
        Value::Null,
        deps.cfg().await.session_timeout_ms,
    )
    .await?
    {
        // Cleared now, or by an earlier attempt whose reply was lost.
        None => {}
        Some(current) if current.is_null() => {}
        Some(current) => {
            return Err(failure(format!(
                "dispatch witness {} changed under its dispatch: {current}",
                ticket.id
            )));
        }
    }
    deps.deletion_changed.notify_waiters();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_stored_legacy_operations_default_attempt_to_one() {
        let snapshot = json!({"operation_id":"op", "session_id":"child2", "status":"failed", "deleted_session_ids":[]});
        assert!(serde_json::from_value::<Snapshot>(snapshot.clone()).is_err());
        let stored = json!({"snapshot":snapshot, "deadline":0, "members":[], "parent":null,
            "name":"child2", "planned":false, "notified":false});
        assert_eq!(
            serde_json::from_value::<Operation>(stored)
                .unwrap()
                .snapshot
                .attempt,
            1
        );
    }

    // Prevents: a deleted tree whose sub-agent in another harness keeps
    // working (chat-harnesses H32).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn deleting_a_tree_stops_a_member_another_harness_runs() {
        use crate::functions::ext_turn::tests::{Stack, foreign_session, start};
        let stack = Stack::new().await.with_fake_worker().await;
        foreign_session(&stack);
        let turn = start(&stack, "work").await;
        let mut op = Operation {
            snapshot: Snapshot {
                operation_id: "op".into(),
                attempt: 1,
                session_id: "parent".into(),
                status: DeletionStatus::Deleting,
                deleted_session_ids: vec![],
                error: None,
            },
            deadline: AgentMessage::now_ms() + DEADLINE_MS,
            members: vec!["parent".into(), "s1".into()],
            parent: None,
            name: "parent".into(),
            planned: true,
            notified: false,
            given_up: false,
        };
        // What follows the stop (the iii records, the erase) is not this test's.
        let _ = prepare(&stack.deps, &mut op).await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while stack.calls("acp-fake::harness::cancel").is_empty()
            && tokio::time::Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            stack.calls("acp-fake::harness::cancel"),
            vec![json!({ "session_id": "s1", "turn_id": turn })]
        );
        assert!(stack.record("s1").await.stopping);
    }

    #[test]
    fn operation_identity_is_stable_and_scoped_to_selected_root() {
        assert_eq!(operation_id("child2"), operation_id("child2"));
        assert_ne!(operation_id("parent"), operation_id("child2"));
    }

    #[test]
    fn notification_names_cancellation_not_a_successful_child_result() {
        let op = Operation {
            snapshot: Snapshot {
                operation_id: "op".into(),
                attempt: 1,
                session_id: "child2".into(),
                status: DeletionStatus::Deleting,
                deleted_session_ids: vec![],
                error: None,
            },
            deadline: 0,
            members: vec!["child2".into(), "grandchild1".into()],
            parent: Some("parent".into()),
            name: "Research".into(),
            planned: true,
            notified: false,
            given_up: false,
        };
        let text = notification(&op);
        for required in [
            "Research",
            "child2",
            "grandchild1",
            "grandchild1",
            "User-requested cancellation",
            "Do not await",
            "do not recreate",
        ] {
            assert!(text.contains(required), "missing {required}");
        }
        assert!(!text.contains(", child1"));
    }

    #[test]
    fn public_snapshot_rejects_zero_attempt() {
        let snapshot = json!({"operation_id":"op", "attempt":0, "session_id":"s", "status":"deleting", "deleted_session_ids":[]});
        assert!(serde_json::from_value::<Snapshot>(snapshot).is_err());
    }

    #[test]
    fn snapshot_schema_rejects_zero_attempt() {
        let schema = serde_json::to_value(crate::surface::schema_value::<Snapshot>()).unwrap();
        let validator = jsonschema::JSONSchema::compile(&schema).unwrap();
        let valid = json!({"operation_id":"op", "attempt":1, "session_id":"s", "status":"deleting", "deleted_session_ids":[]});
        let invalid = json!({"operation_id":"op", "attempt":0, "session_id":"s", "status":"deleting", "deleted_session_ids":[]});
        assert!(validator.is_valid(&valid));
        assert!(!validator.is_valid(&invalid));
    }
}
