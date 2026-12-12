//! The functions the worker registers: each agent's own in its namespace
//! `acp-<key>` (the harness's `harness::*` and the agents' `task`), and the
//! worker's `acp-client::agents::*`, `acp-client::background::*` and
//! `acp-client::sessions::preview`.

use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::background::{self, ListRequest, ReadRequest, StopRequest, shape};
use crate::config::AgentEntry;
use crate::host::{CallFuture, FunctionDef, Handler};
use crate::manager::{AgentRow, AgentsList, Manager};
use crate::permission::AnswerRequest;
use crate::preview::{PreviewRequest, PreviewResponse};
use crate::reconcile::{Wanted, WantedSet};
use crate::runtime::{AdoptRequest, CancelRequest, ReleaseRequest, TurnRequest};
use crate::sessions::SessionsRequest;
use crate::task::{TaskRequest, TaskResponse};

pub const AGENTS_LIST: &str = "acp-client::agents::list";
pub const AGENTS_PROBE: &str = "acp-client::agents::probe";
pub const SESSIONS_PREVIEW: &str = "acp-client::sessions::preview";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EmptyRequest {}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProbeRequest {
    /// The key of the agent's entry.
    pub agent: String,
}

/// The harness finds these in its registry snapshot's internal ids, so they
/// are tagged internal and never private.
fn internal() -> Value {
    json!({"internal": true})
}

/// A handler that answers for the agent `key` while the manager lives. It
/// holds no entry, so an edit that leaves the definition equal keeps it.
fn handler<F, Fut>(manager: &Arc<Manager>, key: &str, answer: F) -> Handler
where
    F: Fn(Arc<Manager>, String, Value) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Value, String>> + Send + 'static,
{
    let manager = Arc::downgrade(manager);
    let key = key.to_string();
    Arc::new(move |input: Value| -> CallFuture {
        match manager.upgrade() {
            Some(manager) => Box::pin(answer(manager, key.clone(), input)),
            None => Box::pin(async { Err("The acp-client worker is shutting down.".to_string()) }),
        }
    })
}

fn wanted(
    entry: &AgentEntry,
    suffix: &str,
    description: String,
    request_format: Value,
    handler: Handler,
) -> (String, Wanted) {
    let id = format!("{}::harness::{suffix}", entry.harness_id());
    let def = FunctionDef {
        id: id.clone(),
        description,
        request_format,
        response_format: json!({"type": "object"}),
        metadata: internal(),
    };
    (id, Wanted { def, handler })
}

/// No `additionalProperties: false`: the engine adds `_caller_worker_id`.
fn no_fields() -> Value {
    json!({"type": "object", "properties": {}})
}

/// The functions of one enabled agent.
pub fn agent_functions(manager: &Arc<Manager>, entry: &AgentEntry) -> WantedSet {
    WantedSet::from([
        wanted(
            entry,
            "describe",
            // Names the agent, so a rename registers it again.
            format!("The ACP agent {} as a Chat harness.", entry.name),
            no_fields(),
            handler(manager, &entry.key, |m, key, _| async move {
                m.describe(&key).await
            }),
        ),
        wanted(
            entry,
            "models",
            "The models and efforts this ACP agent offers, from its last probe.".to_string(),
            no_fields(),
            handler(manager, &entry.key, |m, key, _| async move {
                m.models(&key).await
            }),
        ),
        wanted(
            entry,
            "commands",
            "The slash commands this ACP agent last reported: {commands: [{name, description, input_hint?}]}, names without the slash; empty when none are known.".to_string(),
            no_fields(),
            handler(manager, &entry.key, |m, key, _| async move {
                m.commands(&key).await
            }),
        ),
        wanted(
            entry,
            "turn",
            format!("Start one turn of {} in a Chat session.", entry.name),
            // Derived without `deny_unknown_fields`, so `_caller_worker_id` passes.
            serde_json::to_value(schemars::schema_for!(TurnRequest)).expect("a schema serializes"),
            handler(manager, &entry.key, |m, key, input| async move {
                let request: TurnRequest = serde_json::from_value(input)
                    .map_err(|e| format!("Not a turn request: {e}"))?;
                Ok(json!(m.turn(&key, request).await?))
            }),
        ),
        wanted(
            entry,
            "cancel",
            "Stop the running turn of this ACP agent in a Chat session.".to_string(),
            serde_json::to_value(schemars::schema_for!(CancelRequest))
                .expect("a schema serializes"),
            handler(manager, &entry.key, |m, key, input| async move {
                let request: CancelRequest = serde_json::from_value(input)
                    .map_err(|e| format!("Not a cancel request: {e}"))?;
                Ok(json!(m.cancel(&key, request).await))
            }),
        ),
        wanted(
            entry,
            "answer",
            "Answer the question card a running turn of this ACP agent opened.".to_string(),
            serde_json::to_value(schemars::schema_for!(AnswerRequest))
                .expect("a schema serializes"),
            handler(manager, &entry.key, |m, key, input| async move {
                let request: AnswerRequest = serde_json::from_value(input)
                    .map_err(|e| format!("Not an answer request: {e}"))?;
                Ok(json!(m.answer(&key, request).await))
            }),
        ),
        wanted(
            entry,
            "release",
            // Names no agent, so a rename keeps it registered.
            "Between turns, stop this ACP agent's process for a Chat session and forget its agent session, before the harness moves the chat to another harness. Answers busy while a turn runs.".to_string(),
            serde_json::to_value(schemars::schema_for!(ReleaseRequest)).expect("a schema serializes"),
            handler(manager, &entry.key, |m, _, input| async move {
                let request: ReleaseRequest = serde_json::from_value(input)
                    .map_err(|e| format!("Not a release request: {e}"))?;
                Ok(json!(m.release(request).await?))
            }),
        ),
        wanted(
            entry,
            "adopt",
            // Names no agent, so a rename keeps it registered.
            "Before a Chat session's first turn, name the session this ACP agent already has, started outside iii, that the turn resumes. Answers refused with a reason when it cannot. With history: true, it first copies the session's earlier messages, as the agent replays them on ACP session/load, into a chat that has no message yet (up to about 2.5 minutes), and answers history: loaded | none | failed with messages and first_message.".to_string(),
            serde_json::to_value(schemars::schema_for!(AdoptRequest)).expect("a schema serializes"),
            handler(manager, &entry.key, |m, key, input| async move {
                let request: AdoptRequest = serde_json::from_value(input)
                    .map_err(|e| format!("Not an adopt request: {e}"))?;
                Ok(json!(m.adopt(&key, request).await?))
            }),
        ),
        wanted(
            entry,
            "sessions",
            // Names no agent, so a rename keeps it registered.
            "The sessions this ACP agent lists over ACP session/list, for the ADE's import dialog: {status: ok, sessions: [{agent_session_id, cwd, title, updated_at}], truncated} or {status: unsupported | sign_in | failed, message}. Starts the agent for the call (up to 60 s, plus the time to stop the agent) and stops it; opens no session. With cwd (an absolute folder), only that folder's sessions, and the agent starts there.".to_string(),
            serde_json::to_value(schemars::schema_for!(SessionsRequest)).expect("a schema serializes"),
            handler(manager, &entry.key, |m, key, input| async move {
                let request: SessionsRequest = serde_json::from_value(input)
                    .map_err(|e| format!("Not a sessions request: {e}"))?;
                Ok(json!(m.sessions(&key, request).await?))
            }),
        ),
        task(manager, entry),
    ])
}

/// `<ns>::task`, for agents to list and call: not internal.
fn task(manager: &Arc<Manager>, entry: &AgentEntry) -> (String, Wanted) {
    let id = format!("{}::task", entry.harness_id());
    let def = FunctionDef {
        id: id.clone(),
        // Names the agent, so a rename registers it again.
        description: crate::task::description(entry),
        request_format: serde_json::to_value(schemars::schema_for!(TaskRequest))
            .expect("a schema serializes"),
        response_format: serde_json::to_value(schemars::schema_for!(TaskResponse))
            .expect("a schema serializes"),
        metadata: json!({}),
    };
    let handler = handler(manager, &entry.key, |m, key, input| async move {
        let request: TaskRequest =
            serde_json::from_value(input).map_err(|e| format!("Not a task request: {e}"))?;
        Ok(json!(m.task(&key, request).await?))
    });
    (id, Wanted { def, handler })
}

pub fn register_static(iii: &IIIClient, manager: &Arc<Manager>) {
    let m = manager.clone();
    iii.register_function(
        AGENTS_LIST,
        RegisterFunction::new_async(move |_: EmptyRequest| {
            let m = m.clone();
            async move { Ok::<AgentsList, Error>(m.list().await) }
        })
        .description(
            "Every configured ACP agent: its state, why it is not ready, the agent's own name and version, and its live sessions. Also the entries that were skipped and why.",
        )
        .metadata(internal()),
    );
    let m = manager.clone();
    iii.register_function(
        AGENTS_PROBE,
        RegisterFunction::new_async(move |request: ProbeRequest| {
            let m = m.clone();
            async move {
                let row = m.probe(&request.agent).await.map_err(Error::Handler)?;
                Ok::<AgentRow, Error>(row)
            }
        })
        .description(
            "Start an ACP agent once to learn its models, options and sign-in state, then answer its row as acp-client::agents::list does. Waits for the probe.",
        )
        .metadata(internal()),
    );
    let m = manager.clone();
    iii.register_function(
        SESSIONS_PREVIEW,
        RegisterFunction::new_async(move |request: PreviewRequest| {
            let m = m.clone();
            async move {
                let answer = m.preview(request).await.map_err(Error::Handler)?;
                Ok::<PreviewResponse, Error>(answer)
            }
        })
        .description(
            "The end of a session an ACP agent lists, as the agent replays it on ACP session/load, for the ADE's import dialog: {status: ok, messages: [{id, role, text, calls?, call_id?, function_id?, is_error?}], truncated} (the last 50 messages, at most 1 MiB) or {status: unsupported | continued | failed, message}. harness is acp-<agent>. Starts the agent in the session's folder for the call (up to 60 s, plus the time to stop it) and stops it; one at a time per agent; a session a chat already continues answers continued without starting it.",
        )
        .metadata(internal()),
    );
    register_background(iii, manager);
}

/// `acp-client::background::*`: Claude Code's background shells and
/// monitors of a conversation, and the event of their changes.
fn register_background(iii: &IIIClient, manager: &Arc<Manager>) {
    iii.register_function(
        background::ON_CHANGED_FN,
        RegisterFunction::new(|event: Value| Ok::<_, Error>(event))
            .description(background::ON_CHANGED_DESC)
            .request_format(background::format::<shape::Notice>())
            .response_format(background::format::<shape::Notice>())
            .private(),
    );
    let m = manager.clone();
    iii.register_function(
        background::LIST_FN,
        RegisterFunction::new_async(move |request: ListRequest| {
            let m = m.clone();
            async move { m.background_list(request).await.map_err(Error::Handler) }
        })
        .response_format(background::format::<shape::ListAnswer>())
        .description(
            "The background shells and monitors of a conversation's ACP agent (Claude Code's run_in_background Bash calls and Monitor tool): { items: [{ id, kind: shell | monitor, n, tool_call_id, transcript_session_id, subagent_session_id?, command?, ws_url?, description?, state: running | stopping | exited | stopped | lost, exit_code? (exited only, null when unknown), stopped_by? (stopped only: user | agent | timeout | null; timeout is inferred from the deadline), stop_error?, started_at_ms, ended_at_ms?, deadline_ms?, stop_requested_at_ms?, last_line?, bytes, event_count?, output_gen? (shells: up when the output starts over; drop what was read), rev }], now_ms }, oldest first; now_ms is the worker's clock; rev goes up on every change of an item (apply an on-changed notice only when its rev is above the last applied). session_id is the conversation's, or a sub-agent's session (its transcript's items only). Default: what runs and what ended in the last minute; all: true adds every item kept.",
        )
        .metadata(internal()),
    );
    let m = manager.clone();
    iii.register_function(
        background::READ_FN,
        RegisterFunction::new_async(move |request: ReadRequest| {
            let m = m.clone();
            async move { m.background_read(request).await.map_err(Error::Handler) }
        })
        .response_format(background::format::<shape::ReadAnswer>())
        .description(
            "Part of a background item's output; session_id is the conversation's or the sub-agent's whose transcript holds the item. A shell: { id, kind, state, exit_code?, stopped_by?, stop_error?, rev, output_gen, from, next, text, more, truncated }, bytes from the byte offset after (default: the last limit bytes); read on from next. A monitor: { id, kind, state, exit_code?, stopped_by?, stop_error?, rev, events: [{ seq, at_ms, line, stderr? }], next, more, truncated }, the events after the seq after.",
        )
        .metadata(internal()),
    );
    let m = manager.clone();
    iii.register_function(
        background::STOP_FN,
        RegisterFunction::new_async(move |request: StopRequest| {
            let m = m.clone();
            async move { m.background_stop(request).await.map_err(Error::Handler) }
        })
        .response_format(background::format::<shape::StopAnswer>())
        .description(
            "Asks the agent to stop a background shell or monitor with its TaskStop tool: added to the running turn, or a short turn of its own when none runs. session_id is the conversation's or the sub-agent's whose transcript holds the item. Answers { id, state: stopping, via: steering | turn | after_call | pending } at once; the item reads stopping until it ends (on-changed tells), and running again, with stop_error on the item, when TaskStop fails, the agent refuses, or nothing ended it in 2 minutes.",
        )
        .metadata(internal()),
    );
}
