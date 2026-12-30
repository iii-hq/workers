//! The functions the worker registers: each agent's own in its namespace
//! `acp-<key>` (the harness's `harness::*` and the agents' `task`), and the
//! worker's `acp-client::agents::*` and `acp-client::sessions::preview`.

use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::AgentEntry;
use crate::host::{CallFuture, FunctionDef, Handler};
use crate::manager::{AgentRow, AgentsList, Manager};
use crate::options::{OptionsGet, OptionsReset, OptionsSet};
use crate::permission::AnswerRequest;
use crate::preview::{PreviewRequest, PreviewResponse};
use crate::reconcile::{Wanted, WantedSet};
use crate::registry::install::{
    AgentRequest, AnswerRequest as StartAnswer, InstallRequest, Progress, UpdatesRequest,
    VersionRequest,
};
use crate::registry::shelf::{ListRequest, ShowRequest};
use crate::runtime::{AdoptRequest, CancelRequest, ReleaseRequest, SteerRequest, TurnRequest};
use crate::sessions::SessionsRequest;
use crate::task::{TaskRequest, TaskResponse};

pub const AGENTS_LIST: &str = "acp-client::agents::list";
pub const AGENTS_PROBE: &str = "acp-client::agents::probe";
pub const SESSIONS_PREVIEW: &str = "acp-client::sessions::preview";
pub const REGISTRY_LIST: &str = "acp-client::registry::list";
pub const REGISTRY_SHOW: &str = "acp-client::registry::show";
pub const REGISTRY_INSTALL: &str = "acp-client::registry::install";
pub const REGISTRY_STATUS: &str = "acp-client::registry::status";
pub const REGISTRY_ON_CHANGED: &str = "acp-client::registry::on-changed";
pub const REGISTRY_ANSWER: &str = "acp-client::registry::answer";
pub const REGISTRY_STOP: &str = "acp-client::registry::stop";
pub const REGISTRY_INSTALLED: &str = "acp-client::registry::installed";
pub const REGISTRY_SEEN: &str = "acp-client::registry::seen";
pub const REGISTRY_UPDATES: &str = "acp-client::registry::updates";
pub const REGISTRY_BACK: &str = "acp-client::registry::back";
pub const REGISTRY_REMOVE: &str = "acp-client::registry::remove";
pub const SIGN_IN_START: &str = "acp-client::sign_in::start";
pub const SIGN_IN_CHOOSE: &str = "acp-client::sign_in::choose";
pub const SIGN_IN_STATUS: &str = "acp-client::sign_in::status";
pub const SIGN_IN_INPUT: &str = "acp-client::sign_in::input";
pub const SIGN_IN_CANCEL: &str = "acp-client::sign_in::cancel";
pub const SIGN_OUT: &str = "acp-client::sign_out";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EmptyRequest {}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProbeRequest {
    /// The key of the agent's entry.
    pub agent: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StartRequest {
    /// The key of the agent's entry.
    pub agent: String,
    /// The id of the window that asks, 1 to 64 bytes: the sign-in's terminal is its own from now on (see `input`).
    pub owner: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SignInRequest {
    /// The sign-in's id.
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChooseRequest {
    /// The sign-in's id.
    pub id: String,
    /// The id of one of the methods its state lists.
    pub method: String,
    /// The id of the window that asks, 1 to 64 bytes: the sign-in's terminal is its own from now on (see `input`).
    pub owner: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StatusRequest {
    /// The sign-in's id.
    pub id: String,
    /// The version of the state the caller holds.
    pub version: u64,
    /// The position after the last byte of output the caller holds; asks for what comes after it.
    pub output_offset: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InputRequest {
    /// The sign-in's id.
    pub id: String,
    /// What the person typed, at most 65 536 bytes of UTF-8.
    pub secret_data: Option<String>,
    /// The terminal's size: columns and rows, only both together.
    pub cols: Option<u16>,
    pub rows: Option<u16>,
    /// The id of the window that asks, 1 to 64 bytes: it owns the terminal from now on, sets its size and answers its program's queries. Not a permission.
    pub owner: Option<String>,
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
    let mut functions = WantedSet::from([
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
            "The models this ACP agent offers, from its last probe or session, each with its option_descriptors: its effort (id effort, role reasoning), its other options, and its modes (role mode, picked with options::set only).".to_string(),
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
            handler(manager, &entry.key, |m, key, input| async move {
                let request: ReleaseRequest = serde_json::from_value(input)
                    .map_err(|e| format!("Not a release request: {e}"))?;
                Ok(json!(m.release(&key, request).await?))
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
    ]);
    functions.extend(options_functions(manager, entry));
    if entry.protocol == 2 || crate::habits::Habits::of(entry).steer.is_some() {
        functions.extend([wanted(
            entry,
            "steer",
            "Hand a message the person sent while a turn of this ACP agent runs to that turn: {accepted: true} once the agent gets it, else {accepted: false, reason} and the harness queues it.".to_string(),
            serde_json::to_value(schemars::schema_for!(SteerRequest)).expect("a schema serializes"),
            handler(manager, &entry.key, |m, key, input| async move {
                let request: SteerRequest = serde_json::from_value(input)
                    .map_err(|e| format!("Not a steer request: {e}"))?;
                Ok(json!(m.steer(&key, request).await))
            }),
        )]);
    }
    functions
}

/// The view the options functions answer.
const VIEW: &str = "{rev, options: [{id, name, description?, type: select | boolean, permission, value, values?: [{value, name, description?}]}], chosen, asks, auto_allow, auto_allow_level, mode_follows, rules_follow}";

/// The mode and other options a person picks for one chat.
fn options_functions(manager: &Arc<Manager>, entry: &AgentEntry) -> WantedSet {
    // Name no agent, so a rename keeps them registered.
    WantedSet::from([
        wanted(
            entry,
            "options::get",
            format!("This ACP agent's mode and other options as one chat has them, else the settings' defaults: {VIEW}. rev grows with each change; chosen: the chat picked something; asks: a mode was picked, so its permission requests are shown, whatever auto_allow says; auto_allow: a boolean, true when any request is allowed with no card, so for \"edits\" too, and for \"chat\" when the chat's permission mode was full; auto_allow_level: true, \"edits\", \"chat\" or false, as in the settings; mode_follows: the chat's permission mode sets the agent's mode, unless one is picked; rules_follow: it decides with which rules the agent starts, whatever mode is picked. With model, the options of that model, else of the agent's last list."),
            serde_json::to_value(schemars::schema_for!(OptionsGet)).expect("a schema serializes"),
            handler(manager, &entry.key, |m, key, input| async move {
                let request: OptionsGet = serde_json::from_value(input)
                    .map_err(|e| format!("Not an options request: {e}"))?;
                m.options_get(&key, request).await
            }),
        ),
        wanted(
            entry,
            "options::set",
            "Pick a value of one of this ACP agent's options for one chat; picking a mode makes the chat ask before each permission request. Answers the view once stored; the agent takes it with the next message.".to_string(),
            serde_json::to_value(schemars::schema_for!(OptionsSet)).expect("a schema serializes"),
            handler(manager, &entry.key, |m, key, input| async move {
                let request: OptionsSet = serde_json::from_value(input)
                    .map_err(|e| format!("Not an options request: {e}"))?;
                m.options_set(&key, request).await
            }),
        ),
        wanted(
            entry,
            "options::reset",
            "Put one chat's options back to the settings' defaults: auto_allow decides again. Answers the view.".to_string(),
            serde_json::to_value(schemars::schema_for!(OptionsReset)).expect("a schema serializes"),
            handler(manager, &entry.key, |m, key, input| async move {
                let request: OptionsReset = serde_json::from_value(input)
                    .map_err(|e| format!("Not an options request: {e}"))?;
                m.options_reset(&key, request).await
            }),
        ),
        wanted(
            entry,
            "options::on-changed",
            "Called by acp-client, for windows to observe, when a chat's options or the settings' auto_allow changed: {session_id, ...view}. Does nothing.".to_string(),
            // Windows filter on it.
            json!({"type": "object", "required": ["session_id"], "properties": {"session_id": {"type": "string"}}}),
            handler(manager, &entry.key, |_, _, _| async move { Ok(json!({})) }),
        ),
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
    register_registry(iii, manager);
    register_installs(iii, manager);
    register_sign_in(iii, manager);
}

/// For the person's app: the agents they can install.
fn register_registry(iii: &IIIClient, manager: &Arc<Manager>) {
    let m = manager.clone();
    iii.register_function(
        REGISTRY_LIST,
        RegisterFunction::new_async(move |request: ListRequest| {
            let m = m.clone();
            async move { m.registry_list(request).await.map_err(Error::Handler) }
        })
        .description(
            "The agents of the public ACP registry that fit the words, the best fit first; a row with a refusal can't be installed on this computer, and says why. The registry is asked at most once an hour, or a minute after it couldn't be read; without it the last list is answered, with a problem that says so. The words are never sent.",
        )
        .metadata(internal()),
    );
    let m = manager.clone();
    iii.register_function(
        REGISTRY_SHOW,
        RegisterFunction::new_async(move |request: ShowRequest| {
            let m = m.clone();
            async move { m.registry_show(request).await.map_err(Error::Handler) }
        })
        .description(
            "What installing one agent of the public ACP registry would bring onto this computer: the exact address, size, checksum, folder, command and variables, with a fingerprint of all of it. Asks the publisher's server for the size, or npm for every package that comes along, which can take a minute, so call it only for an agent the person opened. Installs nothing.",
        )
        .metadata(internal()),
    );
}

/// For the person's app: what they do with the agents of the list.
fn register_installs(iii: &IIIClient, manager: &Arc<Manager>) {
    let m = manager.clone();
    iii.register_function(
        REGISTRY_INSTALL,
        RegisterFunction::new_async(move |request: InstallRequest| {
            let m = m.clone();
            async move { m.registry_install(request).await.map_err(Error::Handler) }
        })
        .description(
            "Install an agent of the public ACP registry for the person who said yes to its page: only what acp-client::registry::show showed with this fingerprint. Answers at once how it stands; acp-client::registry::status follows it. It is offered in no chat before acp-client::registry::seen.",
        )
        .metadata(internal()),
    );
    let m = manager.clone();
    iii.register_function(
        REGISTRY_STATUS,
        RegisterFunction::new_async(move |request: ShowRequest| {
            let m = m.clone();
            async move { Ok::<_, Error>(m.registry_status(&request.id)) }
        })
        .description(
            "How the latest install of an agent stands: downloading, checking, unsigned (nobody signed the program: it waits up to 15 minutes for acp-client::registry::answer), starting, done or failed with its problem. {id, step: unknown} when the worker knows of none: it started anew, or the install was dismissed or removed.",
        )
        .metadata(internal()),
    );
    iii.register_function(
        REGISTRY_ON_CHANGED,
        RegisterFunction::new_async(|_: Progress| async { Ok::<_, Error>(json!({})) })
            .description(
                "Called by acp-client, to observe, as an install of an agent goes on, with what acp-client::registry::status answers then. Quick steps can be left out, and two close ones can arrive the other way round: status has the current one. Does nothing.",
            )
            .metadata(internal()),
    );
    let m = manager.clone();
    iii.register_function(
        REGISTRY_ANSWER,
        RegisterFunction::new_async(move |request: StartAnswer| {
            let m = m.clone();
            async move { m.registry_answer(request).map_err(Error::Handler) }
        })
        .description("The person's answer whether to start a program nobody signed.")
        .metadata(internal()),
    );
    let m = manager.clone();
    iii.register_function(
        REGISTRY_STOP,
        RegisterFunction::new_async(move |request: VersionRequest| {
            let m = m.clone();
            async move { m.registry_stop(request).await.map_err(Error::Handler) }
        })
        .description(
            "Stop the running install of this version, whatever it is at, and remove what came of it; one that failed is listed no more. The versions installed before stay.",
        )
        .metadata(internal()),
    );
    let m = manager.clone();
    iii.register_function(
        REGISTRY_INSTALLED,
        RegisterFunction::new_async(move |_: EmptyRequest| {
            let m = m.clone();
            async move { m.registry_installed().await.map_err(Error::Handler) }
        })
        .description(
            "The agents installed from the public ACP registry: the version that starts, the one before it, one installed that nobody has seen yet, each with who said yes to it, whether its files were changed, and another version the list has. Also the installs that run, and those that failed since the worker started.",
        )
        .metadata(internal()),
    );
    let m = manager.clone();
    iii.register_function(
        REGISTRY_SEEN,
        RegisterFunction::new_async(move |request: VersionRequest| {
            let m = m.clone();
            async move { done(m.registry_seen(request).await) }
        })
        .description(
            "The person saw the entry of this version of an installed agent: it takes over, and chats can use it. Refused when another one was installed meanwhile, and while the files of the version it replaces can't be read and another version is there to go back to: one of the two would go.",
        )
        .metadata(internal()),
    );
    let m = manager.clone();
    iii.register_function(
        REGISTRY_UPDATES,
        RegisterFunction::new_async(move |request: UpdatesRequest| {
            let m = m.clone();
            async move { done(m.registry_updates(request).await) }
        })
        .description("Turn automatic updates on or off for this installed version of one agent.")
        .metadata(internal()),
    );
    let m = manager.clone();
    iii.register_function(
        REGISTRY_BACK,
        RegisterFunction::new_async(move |request: VersionRequest| {
            let m = m.clone();
            async move { done(m.registry_back(request).await) }
        })
        .description(
            "Back to this version of an installed agent, the one before. The one it replaces is then the one before.",
        )
        .metadata(internal()),
    );
    let m = manager.clone();
    iii.register_function(
        REGISTRY_REMOVE,
        RegisterFunction::new_async(move |request: AgentRequest| {
            let m = m.clone();
            async move {
                let note = m.registry_remove(request).await.map_err(Error::Handler)?;
                Ok::<_, Error>(note.map_or(json!({}), |note| json!({"note": note})))
            }
        })
        .description(
            "Stop an installed agent, and an install of it that runs, and remove its files. Its own settings and sign-in stay, and so do its chats. Answers a note where iii keeps a key for it, which stays too.",
        )
        .metadata(internal()),
    );
}

fn done(changed: Result<(), String>) -> Result<Value, Error> {
    changed.map(|()| json!({})).map_err(Error::Handler)
}

/// For the person's app: what the agent writes travels under `secret`,
/// which traces mask, and nobody may observe these calls.
fn register_sign_in(iii: &IIIClient, manager: &Arc<Manager>) {
    let m = manager.clone();
    iii.register_function(
        SIGN_IN_START,
        RegisterFunction::new_async(move |request: StartRequest| {
            let m = m.clone();
            async move {
                let state = m.sign_in_start(&request.agent, request.owner).await;
                state.map_err(Error::Handler)
            }
        })
        .description(
            "Start the agent's own sign-in, or give the one that runs for it: {id, agent, state: starting | choose | waiting | terminal | checking | done | failed | cancelled, version, methods?, no_display?, other_ways?, cols?, rows?, owner?, secret?: {url?, message?, code?, output?, output_start?}}. In terminal the agent's own sign-in command runs in a terminal of cols x rows, whose size and queries the window owner handles (the last one that start, choose or input named); its output (base64, from position output_start) comes only from status. It ends after 15 minutes.",
        )
        .metadata(internal())
        .observable(false),
    );
    let m = manager.clone();
    iii.register_function(
        SIGN_IN_CHOOSE,
        RegisterFunction::new_async(move |request: ChooseRequest| {
            let m = m.clone();
            async move {
                let state = m.sign_in_choose(&request.id, &request.method, request.owner);
                state.await.map_err(Error::Handler)
            }
        })
        .description("Pick the method of a sign-in in state choose; answers its state after that.")
        .metadata(internal())
        .observable(false),
    );
    let m = manager.clone();
    iii.register_function(
        SIGN_IN_STATUS,
        RegisterFunction::new_async(move |request: StatusRequest| {
            let m = m.clone();
            async move {
                let (id, version) = (&request.id, request.version);
                let state = m.sign_in_status(id, version, request.output_offset).await;
                state.map_err(Error::Handler)
            }
        })
        .description(
            "A sign-in's state once its version is newer than the one given, or there is output after output_offset, or after 25 s. With output_offset, the output after it (from the oldest kept, the last 256 KiB, when it is older) is in secret.output, base64, starting at secret.output_start.",
        )
        .metadata(internal())
        .observable(false),
    );
    let m = manager.clone();
    iii.register_function(
        SIGN_IN_INPUT,
        RegisterFunction::new_async(move |request: InputRequest| {
            let m = m.clone();
            async move {
                let size = request.cols.zip(request.rows);
                let (data, owner) = (request.secret_data, request.owner);
                let state = m.sign_in_input(&request.id, data, size, owner);
                state.await.map_err(Error::Handler)
            }
        })
        .description(
            "Type secret_data (UTF-8, at most 65 536 bytes; at most 1 MiB waits for the program to read it) into the terminal of a sign-in in state terminal, set its size with cols (2 to 500) and rows (2 to 300) together, and with owner (1 to 64 bytes) make that window the terminal's owner; the same size again makes the program repaint. Answers its state at once.",
        )
        .metadata(internal())
        .observable(false),
    );
    let m = manager.clone();
    iii.register_function(
        SIGN_IN_CANCEL,
        RegisterFunction::new_async(move |request: SignInRequest| {
            let m = m.clone();
            async move { m.sign_in_cancel(&request.id).await.map_err(Error::Handler) }
        })
        .description("End a sign-in and stop its agent; answers its state once it ended.")
        .metadata(internal())
        .observable(false),
    );
    let m = manager.clone();
    iii.register_function(
        SIGN_OUT,
        RegisterFunction::new_async(move |request: ProbeRequest| {
            let m = m.clone();
            async move {
                let row = m.sign_out(&request.agent).await.map_err(Error::Handler)?;
                Ok::<AgentRow, Error>(row)
            }
        })
        .description(
            "Sign the agent out over ACP, or delete the key iii keeps for it, then probe it; answers its row as acp-client::agents::list does, with a note where the person should know more. Refused while a sign-in to it runs.",
        )
        .metadata(internal())
        .observable(false),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every route that has rules refuses agents this prefix.
    #[test]
    fn sign_in_and_install_functions_are_the_persons() {
        for id in [
            REGISTRY_INSTALL,
            REGISTRY_UPDATES,
            SIGN_IN_START,
            SIGN_IN_CHOOSE,
            SIGN_IN_STATUS,
            SIGN_IN_INPUT,
            SIGN_IN_CANCEL,
            SIGN_OUT,
        ] {
            assert!(id.starts_with("acp-client::"), "{id}");
        }
    }
}
