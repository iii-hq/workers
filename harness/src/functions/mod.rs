//! The registered `harness::*` functions. Each `<verb>.rs` holds the typed
//! request/response structs (serde + `schemars::JsonSchema`) and a
//! `pub async fn handle(deps, req)` the registration closure wraps; tests call
//! the same `handle` functions directly (SOP §7).

pub mod agent_named;
pub mod ask_settle;
pub mod budget;
pub mod chat_settings;
pub mod compact;
pub mod context_policy;
pub mod delete_session_tree;
pub mod ext_turn;
pub mod filesystem;
pub mod folders;
pub mod function_call;
pub mod function_resolve;
pub mod harnesses;
pub mod hold_queued;
pub mod hooks_list;
pub mod link_card;
pub mod metrics;
pub mod observe;
pub mod observer_deliver;
pub mod observers_list;
pub mod on_session_deleted;
pub mod outside;
pub mod projects;
pub mod repick_queued;
pub mod resume;
pub mod send;
pub mod send_queued;
pub mod session_tree;
pub mod spawn;
pub mod status;
pub mod stop;
pub mod stop_and_hold;
pub mod sweep_pending;
pub mod switch;
pub mod system_prompt;
pub mod teardown;
pub mod turn;

use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::linked_items;
use crate::titles::regenerate;

pub const SEND_ID: &str = "harness::send";
pub const SEND_DESC: &str = "Entry point: ensure the session, persist the incoming message, and kick off a turn; returns \
     fast (or merges into a running turn).";

pub const COMPACT_ID: &str = "harness::compact";
pub const COMPACT_DESC: &str = "Compact a session's conversation now and wait for the outcome: summarise its older \
     history with the session's (or the named) model, keep the recent tail verbatim, and tell \
     every client watching the session. `/compact` through harness::send starts the same \
     compaction without waiting. Only a person does either: agents are refused.";

pub const SPAWN_ID: &str = "harness::spawn";
pub const SPAWN_DESC: &str = "Spawn a sub-agent in a child session (never an observer target) and return \
     { child_session_id, child_turn_id } immediately. When the child ends, its final reply \
     notifies you as `[notification] child <name> finished: …`; if you created another observer that notifies you in \
     the same turn (a timer, a cron tick, a workflow run's end or a shell job's end does not count), only a \
     failed or max_turns end notifies you (`[notification] child ended: …`). End your turn once every child is spawned; never \
     poll. `harness::status` gives child health; a child transcript read while its status \
     is running is partial. Children are leaves unless options.orchestrator is true. To run \
     the child in Claude Code, pass `harness: \"claude-code\"` and a `model` from \
     `harness::harnesses::models {\"harness\":\"claude-code\"}`; where the approval gate runs, the \
     person approves each such spawn, and its permission questions go to the person, never to you.";

pub const ASK_ID: &str = "harness::ask";
pub const ASK_DESC: &str = "Ask the user for a decision between discrete options: 1-4 questions, 2-4 options each; \
     the UI adds a free-text \"Something else\" choice, so do not include one. The questions are shown \
     as a clickable card in the chat and stay open while you do other work. The answer arrives as a \
     user message (one `Header: answer` line per question; a skipped question reads `(skipped)`, and \
     a dismissed card sends a notice instead of answers), so do not repeat the questions in \
     text. Set `about.class` to `security` for credentials or permissions, `publish` for a release \
     or deployment, `external_cost` for paid spend, or `data` for data access, migration, or deletion. \
     It defaults to `scope` for other questions. Not available to sub-agents or structured-output turns.";

pub const TURN_ID: &str = "harness::turn";
pub const TURN_DESC: &str =
    "Internal durable loop step (enqueued onto the harness-turn queue); not called directly.";

pub const FUNCTION_CALL_ID: &str = "harness::function::call";
pub const FUNCTION_CALL_DESC: &str = "Internal: invoke one iii function (unwrapped from agent_call), enforce the dispatch \
     policy, and capture the normalised result — or report it pending.";

pub const FUNCTION_RESOLVE_ID: &str = "harness::function::resolve";
pub const FUNCTION_RESOLVE_DESC: &str =
    "Internal: settle a pending call's result (or release a held call) and resume the parked turn.";

pub const STOP_ID: &str = "harness::stop";
pub const STOP_DESC: &str =
    "Request cancellation of an in-flight turn (cascades to spawned children).";

pub const STATUS_ID: &str = "harness::status";
pub const STATUS_DESC: &str = "Read a session's current turn. Returns a lean summary by default; pass verbose: true for the \
     full runtime report and untruncated result.";
pub const CONTEXT_POLICY_ID: &str = "harness::context-policy";
pub const CONTEXT_POLICY_DESC: &str = "Return the Harness context-pruning policy for a destination model without making a model request.";

pub const SYSTEM_PROMPT_ID: &str = "harness::system-prompt::get";
pub const SYSTEM_PROMPT_DESC: &str =
    "Preview the system prompt layers a session will use without making a model request.";

pub const SESSION_TREE_ID: &str = "harness::session-tree";
pub const SESSION_TREE_DESC: &str =
    "Read the durable root-and-descendant session tree for one harness run.";

pub const METRICS_ID: &str = "harness::metrics";
pub const METRICS_DESC: &str = "Aggregate durable model usage, function outcomes, and available trace/span observability \
     for the session tree `root_session_id` belongs to (`session_id` is accepted as an alias, \
     and a sub-agent id is resolved to its root). `complete` is true only after every session \
     in the durable tree has reached a terminal turn. Pass `omit_context: true` when you only \
     need the counters and cost: each session's context snapshot is then left out. A forked \
     session (a side chat) does not count the history it copied: its row reports it apart \
     as `forked`, and `totals` leave it out.";

pub const TEARDOWN_ID: &str = "harness::teardown";
pub const TEARDOWN_DESC: &str =
    "Internal control-plane: remove the observers a root harness session tree created.";

pub const UNQUEUE_ID: &str = "harness::unqueue";
pub const UNQUEUE_DESC: &str = "Internal control-plane: remove a still-parked queued message by entry_id (the console's edit-queued path).";

pub const EDIT_QUEUED_ID: &str = "harness::edit_queued";
pub const EDIT_QUEUED_DESC: &str = "Internal control-plane: edit a still-parked queued message in place by entry_id, preserving its queue position.";

pub const MOVE_QUEUED_ID: &str = "harness::move_queued";
pub const MOVE_QUEUED_DESC: &str = "Internal control-plane: move a still-parked queued message to another place in the queue by entry_id (the console's reorder and send next).";

pub const HOLD_QUEUED_ID: &str = "harness::hold_queued";
pub const HOLD_QUEUED_DESC: &str = "Internal control-plane: `held: true` holds one still-parked queued message by entry_id at its place while the person edits it, `held: false` lets it go on.";
pub const REPICK_QUEUED_ID: &str = "harness::repick_queued";
pub const REPICK_QUEUED_DESC: &str = "Internal control-plane: the person picked another model, effort or speed for the conversation: puts it into the still-parked queued messages that follow the conversation's (`options.model_follows` of their send), held or not. Nothing else of them changes. `changed` says how many.";
pub const SEND_QUEUED_ID: &str = "harness::send_queued";
pub const SEND_QUEUED_DESC: &str = "Internal control-plane: send one still-parked queued message now by entry_id (the console's Send now): a running turn takes it in, an idle session starts a turn with it. `sent` says what became of it.";

pub const STOP_AND_HOLD_ID: &str = "harness::stop_and_hold";
pub const STOP_AND_HOLD_DESC: &str = "Internal control-plane: a person's Stop that holds the session's queued messages where they are instead of writing them to the transcript; harness::resume_queued or the person's next message sends them. Safe to repeat.";

pub const RESUME_QUEUED_ID: &str = "harness::resume_queued";
pub const RESUME_QUEUED_DESC: &str = "Internal control-plane: release the session's held queued messages (held since a restart or a Stop); an idle session starts a turn with them. Safe to repeat.";

pub const FILESYSTEM_GRANT_ID: &str = "harness::filesystem::grant";
pub const FILESYSTEM_GRANT_DESC: &str =
    "Internal control-plane: grant a session access to an additional filesystem root.";

pub const FILESYSTEM_GRANTS_ID: &str = "harness::filesystem::grants";
pub const FILESYSTEM_GRANTS_DESC: &str =
    "Internal control-plane: list additional filesystem roots granted to a session.";

pub const FILESYSTEM_REVOKE_ID: &str = "harness::filesystem::revoke";
pub const FILESYSTEM_REVOKE_DESC: &str =
    "Internal control-plane: revoke a session's access to an additional filesystem root.";

pub const FILESYSTEM_INFO_ID: &str = "harness::filesystem::info";
pub const FILESYSTEM_INFO_DESC: &str =
    "Internal control-plane: the default working-directory root new sessions are scoped to.";

/// Register one typed handler under `id`, mapping `HarnessError` into the bus
/// error shape (`code: message`).
pub(crate) fn register<Req, Resp, F, Fut>(
    iii: &Arc<IIIClient>,
    deps: &Arc<Deps>,
    id: &str,
    description: &str,
    handler: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Deps>, Req) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = Result<Resp, HarnessError>> + Send + 'static,
{
    register_meta(iii, deps, id, description, None, handler);
}

/// Like [`register_internal`], but additionally tags the function
/// `trace_hidden: true` so trace UIs hide its spans by default (users can
/// unhide them from the span filter). Used for dispatch machinery whose spans
/// duplicate a better span — the `harness::turn` wrappers stack three
/// near-identical bars around the `harness::turn step` scope span that
/// actually carries the turn (and, for sub-agents, the task title). Dispatch
/// machinery is trusted loop plumbing invoked by id, so it also stays off the
/// discoverable `engine::functions::list` (`internal: true`). See
/// workers/docs/sops/trace-hidden-functions.md.
fn register_trace_hidden<Req, Resp, F, Fut>(
    iii: &Arc<IIIClient>,
    deps: &Arc<Deps>,
    id: &str,
    description: &str,
    handler: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Deps>, Req) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = Result<Resp, HarnessError>> + Send + 'static,
{
    let meta = serde_json::json!({ "internal": true, "trace_hidden": true });
    register_meta(iii, deps, id, description, Some(meta), handler);
}

fn register_meta<Req, Resp, F, Fut>(
    iii: &Arc<IIIClient>,
    deps: &Arc<Deps>,
    id: &str,
    description: &str,
    metadata: Option<Value>,
    handler: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Deps>, Req) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = Result<Resp, HarnessError>> + Send + 'static,
{
    let deps = deps.clone();
    let mut registration = RegisterFunction::new_async(move |req: Req| {
        let deps = deps.clone();
        let handler = handler.clone();
        async move { handler(deps, req).await.map_err(Error::from) }
    })
    .description(description);
    if let Some(meta) = metadata {
        registration = registration.metadata(meta);
    }
    iii.register_function(id, registration);
}

/// Like [`register`], but tags the registration `metadata.internal = true` so
/// the default `engine::functions::list` hides it: trusted control-plane /
/// loop plumbing, invoked by id, never meant for agent discovery (mirrors the
/// deny rules in iii-permissions.yaml).
pub(crate) fn register_internal<Req, Resp, F, Fut>(
    iii: &Arc<IIIClient>,
    deps: &Arc<Deps>,
    id: &str,
    description: &str,
    handler: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Deps>, Req) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = Result<Resp, HarnessError>> + Send + 'static,
{
    register_meta(
        iii,
        deps,
        id,
        description,
        Some(serde_json::json!({ "internal": true })),
        handler,
    );
}

/// [`register`] variant for an observer target kept OFF the agent catalog
/// (`metadata.internal = true`): delivery plumbing the intercept aims
/// observers at by id, never something an agent discovers or calls.
fn register_internal_with_metadata<Req, Resp, F, Fut>(
    iii: &Arc<IIIClient>,
    deps: &Arc<Deps>,
    id: &str,
    description: &str,
    handler: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Deps>, Req, Option<Value>) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = Result<Resp, HarnessError>> + Send + 'static,
{
    register_with_metadata_meta(
        iii,
        deps,
        id,
        description,
        Some(serde_json::json!({ "internal": true })),
        handler,
    );
}

fn register_with_metadata_meta<Req, Resp, F, Fut>(
    iii: &Arc<IIIClient>,
    deps: &Arc<Deps>,
    id: &str,
    description: &str,
    metadata: Option<Value>,
    handler: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Deps>, Req, Option<Value>) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = Result<Resp, HarnessError>> + Send + 'static,
{
    let deps = deps.clone();
    let mut registration = RegisterFunction::new_async(move |req: Req, meta: Option<Value>| {
        let deps = deps.clone();
        let handler = handler.clone();
        async move { handler(deps, req, meta).await.map_err(Error::from) }
    })
    .description(description);
    if let Some(meta) = metadata {
        registration = registration.metadata(meta);
    }
    iii.register_function(id, registration);
}

pub fn register_all(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    crate::child_report::register(iii, deps);
    crate::chat_key::register_functions(iii, deps);
    register_internal(
        iii,
        deps,
        delete_session_tree::DELETE_ID,
        "Durably cancel and delete only the selected session subtree; returns an operation snapshot.",
        |d, r| async move { delete_session_tree::handle(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        delete_session_tree::STATUS_ID,
        "Read a durable session subtree deletion snapshot, or null if unknown.",
        |d, r| async move { delete_session_tree::status(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        delete_session_tree::RUN_ID,
        "Internal queued subtree deletion continuation.",
        |d, r| async move { delete_session_tree::run(&d, r).await },
    );
    register_internal(iii, deps, SEND_ID, SEND_DESC, |d, r| async move {
        send::handle_call(&d, r).await
    });
    register_internal(iii, deps, COMPACT_ID, COMPACT_DESC, |d, r| async move {
        compact::handle(&d, r).await
    });
    register(iii, deps, SPAWN_ID, SPAWN_DESC, |d, r| async move {
        spawn::handle(&d, r).await
    });
    // Catalog-visible so the model finds it; the turn loop intercepts the
    // call, and this handler only answers direct calls (always an error).
    register(iii, deps, ASK_ID, ASK_DESC, |_d, r| async move {
        crate::ask::direct_handle(r).await
    });
    // Same pattern: the turn loop answers it with the turn's own record.
    register(
        iii,
        deps,
        crate::agent_extend::EXTEND_ID,
        crate::agent_extend::TOOL_DESC,
        |_d, r| async move { crate::agent_extend::direct_handle(r).await },
    );
    // Same pattern: the turn loop answers it with the turn's own session.
    register(
        iii,
        deps,
        crate::todo::TODO_ID,
        crate::todo::TOOL_DESC,
        |_d, r| async move { crate::todo::direct_handle(r).await },
    );
    register_internal(
        iii,
        deps,
        crate::ask_store::ANSWER_ID,
        "Answer a durable ask; only human console/operator calls may answer.",
        |d, r| async move { crate::ask_store::answer(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        crate::ask_store::DISMISS_ID,
        "Dismiss a stale ask without telling the agent; only human console/operator calls may dismiss.",
        |d, r| async move { crate::ask_store::dismiss(&d, r).await },
    );
    register(
        iii,
        deps,
        crate::ask_store::WITHDRAW_ID,
        "Withdraw a question that no longer needs an answer. Agent calls always target their own session.",
        |d, r| async move { crate::ask_store::withdraw(&d, r).await },
    );
    register(
        iii,
        deps,
        crate::ask_store::LIST_ID,
        "List durable asks, including closed entries, with optional session and state filters.",
        |d, r| async move { crate::ask_store::list(&d, r).await },
    );
    // The worker an answer went to reports its relay; the caller is checked
    // in the handler, from the invocation the engine stamped.
    register_internal(
        iii,
        deps,
        crate::ask_store::RELAY_ID,
        crate::ask_store::RELAY_DESC,
        |d, r| async move {
            let caller = crate::ask_store::RelayCaller::current();
            crate::ask_store::relay(&d, r, caller).await
        },
    );
    register_internal(
        iii,
        deps,
        crate::needs_you::LIST_ID,
        crate::needs_you::LIST_DESC,
        |d, r| async move { crate::needs_you::list(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        crate::background::LIST_ID,
        crate::background::LIST_DESC,
        |d, r| async move { crate::background::list(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        crate::background::READ_ID,
        crate::background::READ_DESC,
        |d, r| async move { crate::background::read(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        crate::background::STOP_ID,
        crate::background::STOP_DESC,
        |d, r| async move { crate::background::stop(&d, r).await },
    );
    register(
        iii,
        deps,
        link_card::ID,
        "Link the calling session tree's root to a kanban card without replacing other session metadata.",
        |d, r| async move { link_card::handle(&d, r).await },
    );
    register(
        iii,
        deps,
        linked_items::LINK_ID,
        linked_items::LINK_DESC,
        |d, r| async move { linked_items::link(&d, r).await },
    );
    register(
        iii,
        deps,
        linked_items::UNLINK_ID,
        linked_items::UNLINK_DESC,
        |d, r| async move { linked_items::unlink(&d, r).await },
    );
    register(
        iii,
        deps,
        linked_items::LINKS_ID,
        linked_items::LINKS_DESC,
        |d, r| async move { linked_items::links(&d, r).await },
    );
    register(
        iii,
        deps,
        linked_items::LINKED_CHATS_ID,
        linked_items::LINKED_CHATS_DESC,
        |d, r| async move { linked_items::linked_chats(&d, r).await },
    );
    // An agent outside iii calls them with `iii call`, which then says whose
    // chat it is by itself (crates/caller-session).
    let callers = || Some(serde_json::json!({ "caller_session_field": "session_id" }));
    register_meta(
        iii,
        deps,
        crate::tell::TELL_ID,
        crate::tell::TELL_DESC,
        callers(),
        |d, r| async move { crate::tell::handle(&d, r).await },
    );
    register_meta(
        iii,
        deps,
        crate::tell::peers::PEERS_ID,
        crate::tell::peers::PEERS_DESC,
        callers(),
        |d, r| async move { crate::tell::peers::handle(&d, r).await },
    );
    // Catalog-visible so the model finds the observe controls; the turn loop
    // intercepts the calls, and these handlers answer direct calls, which
    // name the session they act for.
    register(
        iii,
        deps,
        observe::OBSERVE_ID,
        observe::OBSERVE_DIRECT_DESC,
        |d, r| async move { observe::direct_observe(&d, r).await },
    );
    register(
        iii,
        deps,
        observe::UNOBSERVE_ID,
        observe::UNOBSERVE_DIRECT_DESC,
        |d, r| async move { observe::direct_unobserve(&d, r).await },
    );
    // The ONE target every agent-created observer delivers to. Registered,
    // kept off the catalog: agents describe their target when they observe
    // and never call this themselves. It receives the Observed envelope from
    // iii's delivery, or the payload a source's deliver hook sends through
    // the observer.
    register_internal_with_metadata(
        iii,
        deps,
        observer_deliver::DELIVER_ID,
        observer_deliver::DELIVER_DESC,
        |d, input: observer_deliver::DeliverInput, meta| async move {
            observer_deliver::deliver(&d, input, meta).await
        },
    );
    register_trace_hidden(iii, deps, TURN_ID, TURN_DESC, |d, r| async move {
        turn::handle(&d, r).await
    });
    register_internal(
        iii,
        deps,
        FUNCTION_CALL_ID,
        FUNCTION_CALL_DESC,
        |d, r| async move { function_call::handle(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        FUNCTION_RESOLVE_ID,
        FUNCTION_RESOLVE_DESC,
        |d, r| async move { function_resolve::handle(&d, r).await },
    );
    register_internal(iii, deps, STOP_ID, STOP_DESC, |d, r| async move {
        stop::handle_call(&d, r).await
    });
    register(iii, deps, STATUS_ID, STATUS_DESC, |d, r| async move {
        status::handle(&d, r).await
    });
    register_internal(
        iii,
        deps,
        SYSTEM_PROMPT_ID,
        SYSTEM_PROMPT_DESC,
        |d, r| async move { system_prompt::handle(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        CONTEXT_POLICY_ID,
        CONTEXT_POLICY_DESC,
        |d, r| async move { context_policy::handle(&d, r).await },
    );
    register(
        iii,
        deps,
        SESSION_TREE_ID,
        SESSION_TREE_DESC,
        |d, r| async move { session_tree::handle(&d, r).await },
    );
    register(iii, deps, METRICS_ID, METRICS_DESC, |d, r| async move {
        metrics::handle(&d, r).await
    });
    register_internal(iii, deps, TEARDOWN_ID, TEARDOWN_DESC, |d, r| async move {
        teardown::handle(&d, r).await
    });
    register(
        iii,
        deps,
        observers_list::OBSERVERS_LIST_ID,
        observers_list::OBSERVERS_LIST_DESC,
        |d, r| async move { observers_list::list(&d, r).await },
    );
    register(
        iii,
        deps,
        observers_list::OBSERVERS_DISPOSE_ID,
        observers_list::OBSERVERS_DISPOSE_DESC,
        |d, r| async move { observers_list::dispose(&d, r).await },
    );
    // The chat list's "waiting on an observer" mark — console control plane.
    register_internal(
        iii,
        deps,
        observers_list::OBSERVERS_WAITING_ID,
        observers_list::OBSERVERS_WAITING_DESC,
        |d, r| async move { observers_list::waiting(&d, r).await },
    );

    // Trusted control-plane (console) — registered, kept off the agent catalog.
    register_internal(iii, deps, UNQUEUE_ID, UNQUEUE_DESC, |d, r| async move {
        send::unqueue(&d, r).await
    });
    register_internal(
        iii,
        deps,
        EDIT_QUEUED_ID,
        EDIT_QUEUED_DESC,
        |d, r| async move { send::edit_queued(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        MOVE_QUEUED_ID,
        MOVE_QUEUED_DESC,
        |d, r| async move { send::move_queued(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        RESUME_QUEUED_ID,
        RESUME_QUEUED_DESC,
        |d, r| async move { crate::held_queue::resume(&d, r).await },
    );
    // A stopped chat goes on: the person's Resume, and what it would do.
    register_internal(
        iii,
        deps,
        resume::GET_ID,
        resume::GET_DESC,
        |d, r| async move { resume::get(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        resume::RESUME_ID,
        resume::RESUME_DESC,
        |d, r| async move { resume::resume(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        SEND_QUEUED_ID,
        SEND_QUEUED_DESC,
        |d, r| async move { send_queued::handle(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        HOLD_QUEUED_ID,
        HOLD_QUEUED_DESC,
        |d, r| async move { hold_queued::handle(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        REPICK_QUEUED_ID,
        REPICK_QUEUED_DESC,
        |d, r| async move { repick_queued::handle(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        STOP_AND_HOLD_ID,
        STOP_AND_HOLD_DESC,
        |d, r| async move { stop_and_hold::handle(&d, r).await },
    );
    // The console's ask card records (and reads back) what became of each card.
    register_internal(
        iii,
        deps,
        ask_settle::SETTLE_ID,
        ask_settle::SETTLE_DESC,
        |d, r| async move { ask_settle::settle(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        ask_settle::SETTLEMENTS_ID,
        ask_settle::SETTLEMENTS_DESC,
        |d, r| async move { ask_settle::settlements(&d, r).await },
    );

    // Internal filesystem grant controls — registered for trusted callers, kept
    // off the model-facing catalog.
    register_internal(
        iii,
        deps,
        FILESYSTEM_GRANT_ID,
        FILESYSTEM_GRANT_DESC,
        |d, r| async move { filesystem::grant(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        FILESYSTEM_GRANTS_ID,
        FILESYSTEM_GRANTS_DESC,
        |d, r| async move { filesystem::grants(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        FILESYSTEM_REVOKE_ID,
        FILESYSTEM_REVOKE_DESC,
        |d, r| async move { filesystem::revoke(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        FILESYSTEM_INFO_ID,
        FILESYSTEM_INFO_DESC,
        |d, r| async move { filesystem::info(&d, r).await },
    );

    // Saved-folder catalogue (D25) — trusted console control-plane, a
    // harness-owned JSON file, absent from the agent catalog.
    register_internal(
        iii,
        deps,
        folders::LIST_ID,
        folders::LIST_DESC,
        |d, r| async move { folders::list(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        folders::UPSERT_ID,
        folders::UPSERT_DESC,
        |d, r| async move { folders::upsert(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        folders::DELETE_ID,
        folders::DELETE_DESC,
        |d, r| async move { folders::delete(&d, r).await },
    );

    // Chat projects — control-plane like the rest (D54), off the default
    // catalog. Agents may still call `list` by id (iii-permissions.yaml
    // allows it; its description asks for `version: 2`); the writes are the
    // console's and the apps'.
    register_internal(
        iii,
        deps,
        projects::LIST_ID,
        projects::LIST_DESC,
        |d, r| async move { projects::list(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        projects::CREATE_ID,
        projects::CREATE_DESC,
        |d, r| async move { projects::create(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        projects::UPDATE_ID,
        projects::UPDATE_DESC,
        |d, r| async move { projects::update(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        projects::DELETE_ID,
        projects::DELETE_DESC,
        |d, r| async move { projects::delete(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        projects::ASSIGN_ID,
        projects::ASSIGN_DESC,
        |d, r| async move { projects::assign(&d, r).await },
    );
    // D26 shim for apps released before chat projects.
    register_internal(
        iii,
        deps,
        projects::UPSERT_ID,
        projects::UPSERT_DESC,
        |d, r| async move { projects::upsert_shim(&d, r).await },
    );

    // The context pane and the Chat settings — console and app control-plane.
    register_internal(
        iii,
        deps,
        crate::context_items::CONTEXT_ITEMS_ID,
        crate::context_items::CONTEXT_ITEMS_DESC,
        |d, r| async move { crate::context_items::handle(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        chat_settings::GET_ID,
        chat_settings::GET_DESC,
        |d, r| async move { chat_settings::get(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        chat_settings::SET_ID,
        chat_settings::SET_DESC,
        |d, r| async move { chat_settings::set(&d, r).await },
    );

    // Sidechats (chat-projects phase 2, D14-D16) — console and app
    // control-plane like the rest (D37), off the default catalog.
    register_internal(
        iii,
        deps,
        crate::side_chat::OPEN_ID,
        crate::side_chat::OPEN_DESC,
        |d, r| async move { crate::side_chat::open(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        crate::side_chat::CLOSE_ID,
        crate::side_chat::CLOSE_DESC,
        |d, r| async move { crate::side_chat::close(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        crate::side_chat::KEEP_ID,
        crate::side_chat::KEEP_DESC,
        |d, r| async move { crate::side_chat::keep(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        crate::side_chat::SUMMARIZE_ID,
        crate::side_chat::SUMMARIZE_DESC,
        |d, r| async move { crate::side_chat::summarize(&d, r).await },
    );

    // Calls made for a conversation outside its turns. Who calls is read in the
    // handler, from the invocation the engine stamped.
    register_internal(
        iii,
        deps,
        outside::CALL_ID,
        outside::CALL_DESC,
        |d, r| async move {
            let caller = crate::ask_store::RelayCaller::current();
            outside::call(&d, r, caller).await
        },
    );
    register_internal(
        iii,
        deps,
        outside::JUDGE_ID,
        outside::JUDGE_DESC,
        |d, r| async move { outside::judge(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        outside::ASKED_ID,
        outside::ASKED_DESC,
        |d, r| async move { outside::asked(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        outside::ANSWER_ID,
        outside::ANSWER_DESC,
        |d, r| async move {
            let caller = crate::ask_store::RelayCaller::current();
            outside::answer(&d, r, caller).await
        },
    );
    outside::feed::register(deps);

    // A conversation's limits (chat-harnesses Part 9).
    {
        use crate::limits::check;
        register_internal(
            iii,
            deps,
            check::CHECK_ID,
            check::CHECK_DESC,
            |d, r| async move { check::check(&d, r).await },
        );
        register_internal(
            iii,
            deps,
            check::GET_ID,
            check::GET_DESC,
            |d, r| async move { check::get(&d, r).await },
        );
        register_internal(
            iii,
            deps,
            check::FORGET_ID,
            check::FORGET_DESC,
            |d, r| async move { check::forget_all(&d, r).await },
        );
        register_internal(
            iii,
            deps,
            check::ALWAYS_ID,
            check::ALWAYS_DESC,
            |d, r| async move { check::allow_always(&d, r).await },
        );
    }

    // The side chat of another harness's conversation (chat-harnesses Part 8).
    {
        use crate::side_chat::consult::{self, source, talk};
        // Offered by the turn loop to such a side chat only, which answers
        // them itself with the conversation it consults.
        register_internal(
            iii,
            deps,
            source::SEARCH_ID,
            source::SEARCH_DESC,
            |_d, r| async move { consult::direct_search(r).await },
        );
        register_internal(
            iii,
            deps,
            source::READ_ID,
            source::READ_DESC,
            |_d, r| async move { consult::direct_read(r).await },
        );
        register_internal(
            iii,
            deps,
            consult::CONSULT_ID,
            consult::CONSULT_DESC,
            |d, r| async move { consult::consult(&d, r).await },
        );
        register_internal(
            iii,
            deps,
            talk::DIGEST_ID,
            talk::DIGEST_DESC,
            |d, r| async move { talk::digest(&d, r).await },
        );
        register_internal(
            iii,
            deps,
            talk::SAID_ID,
            talk::SAID_DESC,
            |d, r| async move { talk::said(&d, r).await },
        );
        register_internal(
            iii,
            deps,
            talk::SETTLE_ID,
            talk::SETTLE_DESC,
            |d, r| async move { talk::settle(&d, r).await },
        );
        register_internal(
            iii,
            deps,
            talk::TAKE_BACK_ID,
            talk::TAKE_BACK_DESC,
            |d, r| async move { talk::take_back(&d, r).await },
        );
    }

    // Claude Code accounts in the Chat (chat-projects phase 4, D142, D133):
    // control-plane like the rest (D37). Agents are denied `harness::retry`,
    // and `harness::usage-limits::*`, what a chat does at its usage limit.
    register_internal(
        iii,
        deps,
        crate::accounts::RETRY_ID,
        crate::accounts::RETRY_DESC,
        |d, r| async move { crate::accounts::retry(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        crate::limit_wait::LIST_ID,
        crate::limit_wait::LIST_DESC,
        |d, r| async move { crate::limit_wait::list(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        crate::limit_wait::CHECK_ID,
        crate::limit_wait::CHECK_DESC,
        |d, r| async move { crate::limit_wait::check(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        crate::limit_wait::CARRY_ON_ID,
        crate::limit_wait::CARRY_ON_DESC,
        |d, r| async move { crate::limit_wait::carry_on(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        crate::limit_wait::DONT_WAIT_ID,
        crate::limit_wait::DONT_WAIT_DESC,
        |d, r| async move { crate::limit_wait::dont_wait(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        crate::accounts::ACCOUNT_SPLIT_ID,
        crate::accounts::ACCOUNT_SPLIT_DESC,
        |d, r| async move { crate::accounts::account_split(&d, r).await },
    );
    // Usage over a window, from the daily ledger (chat-ux W1.9): the
    // settings page's usage part, found by presence.
    register_internal(
        iii,
        deps,
        crate::usage_daily::USAGE_ID,
        crate::usage_daily::USAGE_DESC,
        |d, r| async move { crate::usage_daily::usage(&d, r).await },
    );

    // Autocompact (chat-projects phase 3, D165, D166): control-plane for the
    // settings page, denied to agents. `harness::autocompact::models` is how
    // the surfaces detect phase 3 (D168).
    register_internal(
        iii,
        deps,
        crate::autocompact::MODELS_ID,
        crate::autocompact::MODELS_DESC,
        |d, r| async move { crate::autocompact::models(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        crate::autocompact::LOG_ID,
        crate::autocompact::LOG_DESC,
        |d, r| async move { crate::autocompact::log(&d, r).await },
    );
    // MOT-6023: a workflow run's shared budget ledger.
    register_internal(
        iii,
        deps,
        budget::GET_ID,
        budget::GET_DESC,
        |d, r| async move { budget::get(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        budget::RAISE_ID,
        budget::RAISE_DESC,
        |d, r| async move { budget::raise(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        budget::DELETE_ID,
        budget::DELETE_DESC,
        |d, r| async move { budget::delete(&d, r).await },
    );

    // Chat harnesses (tech-specs/2026-12-chat-harnesses): the harnesses a
    // conversation can run in, for the selector — console and app
    // control-plane, off the default catalog.
    register_internal(
        iii,
        deps,
        harnesses::LIST_ID,
        harnesses::LIST_DESC,
        |d, r| async move { harnesses::list(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        harnesses::MODELS_ID,
        harnesses::MODELS_DESC,
        |d, r| async move { harnesses::models(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        harnesses::COMMANDS_ID,
        harnesses::COMMANDS_DESC,
        |d, r| async move { harnesses::commands(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        hooks_list::ID,
        hooks_list::DESC,
        |d, r| async move { hooks_list::handle(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        ext_turn::REPORT_ID,
        ext_turn::REPORT_DESC,
        |d, r| async move { ext_turn::report(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        ext_turn::ASK_OPEN_ID,
        ext_turn::ASK_OPEN_DESC,
        |d, r| async move { ext_turn::ask_open(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        agent_named::ID,
        agent_named::DESC,
        |d, r| async move { agent_named::handle(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        regenerate::ID,
        regenerate::DESC,
        |d, r| async move { regenerate::handle(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        crate::handoff::RENDER_ID,
        crate::handoff::RENDER_DESC,
        |d, r| async move { crate::handoff::render(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        switch::SWITCH_ID,
        switch::SWITCH_DESC,
        |d, r| async move { switch::handle(&d, r).await },
    );

    // harness-hub W1: the accounts of every agent harness.
    crate::accounts_facade::register(iii, deps);
    crate::context_widgets::register_event(iii, deps);
    crate::context_widgets::register(iii, deps);
    // Internal llm-router change observer — registered, kept off the catalog.
    register_internal(
        iii,
        deps,
        harnesses::ON_ROUTER_CHANGED_ID,
        harnesses::ON_ROUTER_CHANGED_DESC,
        |d, r| async move { harnesses::on_router_changed(&d, r).await },
    );

    // Internal cron target — registered, but kept off the public catalog.
    register_internal(
        iii,
        deps,
        sweep_pending::SWEEP_PENDING_ID,
        sweep_pending::SWEEP_PENDING_DESC,
        |d, r| async move { sweep_pending::handle(&d, r).await },
    );

    // Internal session::on-deleted observer — registered, kept off the catalog.
    register_internal(
        iii,
        deps,
        crate::subscriptions::ON_SESSION_DELETED_ID,
        crate::subscriptions::ON_SESSION_DELETED_DESC,
        |d, r| async move { on_session_deleted::handle_delivered(&d, r).await },
    );

    tracing::info!("all harness::* functions registered");
}

#[cfg(test)]
mod tests {
    use super::{ASK_DESC, SPAWN_DESC};

    #[test]
    fn ask_tool_description_tells_the_model_to_classify_escalated_questions() {
        for guidance in [
            "`security` for credentials or permissions",
            "`publish` for a release or deployment",
            "`external_cost` for paid spend",
            "`data` for data access, migration, or deletion",
            "defaults to `scope`",
        ] {
            assert!(ASK_DESC.contains(guidance), "missing {guidance}");
        }
    }

    /// What `register_all` registers, by id: `true` when the function is on
    /// the default catalog (neither `metadata.internal` nor private).
    async fn registered_visibility() -> std::collections::BTreeMap<String, bool> {
        registered().await.0
    }

    /// The same, and the functions that take the caller's conversation in
    /// their `session_id`.
    async fn registered() -> (
        std::collections::BTreeMap<String, bool>,
        std::collections::BTreeSet<String>,
    ) {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (frames_tx, mut frames) = tokio::sync::mpsc::unbounded_channel::<serde_json::Value>();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let hello = serde_json::json!({"type": "workerregistered", "worker_id": "w",
                "features": ["observe.v2"]});
            socket
                .send(Message::Text(hello.to_string().into()))
                .await
                .unwrap();
            while let Some(Ok(frame)) = socket.next().await {
                let Ok(text) = frame.to_text() else { continue };
                if let Ok(message) = serde_json::from_str::<serde_json::Value>(text)
                    && message["type"] == "registerfunction"
                {
                    let _ = frames_tx.send(message);
                }
            }
        });
        let iii = std::sync::Arc::new(iii_sdk::register_worker(
            &url,
            iii_sdk::InitOptions::default(),
        ));
        let deps = std::sync::Arc::new(crate::deps::Deps::new(
            iii.clone(),
            std::sync::Arc::new(tokio::sync::RwLock::new(std::sync::Arc::new(
                crate::config::WorkerConfig::default(),
            ))),
            crate::discovery::new_cell(),
            crate::skills::new_cell(),
            crate::events::TurnEvents::register(&iii),
            crate::hooks::HookRegistry::register(&iii),
        ));
        super::register_all(&iii, &deps);
        let mut seen = std::collections::BTreeMap::new();
        // The last function `register_all` registers, and the event
        // functions `Deps::new` registers: their frames can come in any
        // order, so the read waits for all of them, then for the stragglers.
        let awaited = [
            crate::side_chat::SUMMARIZE_ID,
            crate::accounts::ACCOUNT_SPLIT_ID,
            "harness::projects::on-changed",
            "harness::chat-settings::on-changed",
            "harness::harnesses::on-models-changed",
            crate::background::ON_CHANGED_ID,
        ];
        let mut callers = std::collections::BTreeSet::new();
        let mut record = |frame: serde_json::Value| {
            let id = frame["id"].as_str().unwrap_or_default().to_string();
            if frame["metadata"]["caller_session_field"] == "session_id" {
                callers.insert(id.clone());
            }
            let internal = frame["metadata"]["internal"] == serde_json::json!(true);
            let private = frame["private"] == serde_json::json!(true);
            seen.insert(id, !internal && !private);
        };
        let mut pending: std::collections::BTreeSet<&str> = awaited.into_iter().collect();
        while !pending.is_empty() {
            let frame = tokio::time::timeout(std::time::Duration::from_secs(10), frames.recv())
                .await
                .expect("every registration reaches the engine")
                .expect("the fake engine is up");
            pending.remove(frame["id"].as_str().unwrap_or_default());
            record(frame);
        }
        while let Ok(Some(frame)) =
            tokio::time::timeout(std::time::Duration::from_millis(300), frames.recv()).await
        {
            record(frame);
        }
        iii.shutdown();
        server.abort();
        (seen, callers)
    }

    // An agent outside iii writes to another chat without saying its own
    // (crates/caller-session): without the field in their metadata, each of
    // its calls comes back with "session_id is missing".
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn only_writing_to_another_chat_takes_the_callers_own() {
        let (_, callers) = registered().await;
        let writing = [crate::tell::peers::PEERS_ID, crate::tell::TELL_ID];
        assert_eq!(callers.iter().collect::<Vec<_>>(), writing);
    }

    /// D54: `harness::projects::list` is internal again, like every harness
    /// control-plane function (agents still call it by id). The default
    /// catalog of `register_all` is the one of origin/main (which added
    /// `harness::ask::list`, `harness::ask::withdraw` and
    /// `harness::link-card`) plus `harness::agent::extend`, `harness::todo` and
    /// the links of a chat (`harness::link` and its kin), which the model must
    /// find. The sidechat functions of phase 2 are control-plane too (D37), and
    /// so are phase 4's `harness::retry` and `harness::metrics::account-split`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn only_the_model_facing_functions_are_on_the_default_catalog() {
        let seen = registered_visibility().await;
        assert_eq!(seen.get("harness::projects::list"), Some(&false));
        for id in [
            "harness::projects::create",
            "harness::projects::update",
            "harness::projects::delete",
            "harness::projects::assign",
            "harness::projects::upsert",
            "harness::folders::list",
            "harness::folders::upsert",
            "harness::folders::delete",
            "harness::context-items",
            "harness::context-widgets",
            "harness::on-context-widget-of-changed",
            "harness::chat-settings::get",
            "harness::chat-settings::set",
            "harness::projects::on-changed",
            "harness::chat-settings::on-changed",
            "harness::side-chat::open",
            "harness::side-chat::close",
            "harness::side-chat::keep",
            "harness::side-chat::summarize",
            "harness::retry",
            "harness::resume",
            "harness::resume::get",
            "harness::usage-limits::list",
            "harness::usage-limits::check",
            "harness::usage-limits::carry-on",
            "harness::usage-limits::dont-wait",
            "harness::usage-limits::on-changed",
            "harness::metrics::account-split",
            "harness::metrics::usage",
            "harness::harnesses::list",
            "harness::harnesses::models",
            "harness::harnesses::commands",
            "harness::harnesses::on-router-changed",
            "harness::harnesses::on-models-changed",
            "harness::hooks::list",
            "harness::turn::report",
            "harness::ask::open",
            "harness::agent-named",
            "harness::regenerate-title",
            "harness::ask::relay",
            "harness::needs-you::list",
            "iii::background::list",
            "iii::background::read",
            "iii::background::stop",
            "iii::background::on-changed",
            "harness::handoff::render",
            "harness::switch",
            "harness::accounts::sign_in::start",
            "harness::accounts::sign_in::status",
            "harness::accounts::sign_in::input",
            "harness::accounts::sign_in::cancel",
            "harness::accounts::set_default",
            "harness::accounts::switch_now",
            "harness::accounts::pin",
            "harness::accounts::update",
            "harness::accounts::remove",
            "harness::accounts::rules",
            "harness::accounts::dismiss",
            "harness::accounts::resolve",
            "harness::accounts::on-changed",
            "harness::accounts::on-tmux-changed",
            crate::chat_key::REGISTER_ID,
            crate::chat_key::REVOKE_ID,
            crate::chat_key::CHECK_ID,
        ] {
            assert_eq!(
                seen.get(id),
                Some(&false),
                "{id} must stay off the default catalog"
            );
        }
        let public: Vec<&str> = seen
            .iter()
            .filter(|(_, public)| **public)
            .map(|(id, _)| id.as_str())
            .collect();
        assert_eq!(
            public,
            [
                "harness::accounts::list",
                "harness::accounts::pins",
                "harness::accounts::usage::read",
                "harness::agent::extend",
                "harness::ask",
                "harness::ask::list",
                "harness::ask::withdraw",
                "harness::link",
                "harness::link-card",
                "harness::linked-chats",
                "harness::links",
                "harness::metrics",
                "harness::observe",
                "harness::observers::dispose",
                "harness::observers::list",
                "harness::peers",
                "harness::session-tree",
                "harness::spawn",
                "harness::status",
                "harness::tell",
                "harness::todo",
                "harness::unlink",
                "harness::unobserve",
            ]
        );
    }

    #[test]
    fn spawn_tool_description_says_the_child_reports_back() {
        assert_eq!(
            SPAWN_DESC,
            "Spawn a sub-agent in a child session (never an observer target) and return \
             { child_session_id, child_turn_id } immediately. When the child ends, its final reply \
             notifies you as `[notification] child <name> finished: …`; if you created another observer that notifies you in \
             the same turn (a timer, a cron tick, a workflow run's end or a shell job's end does not count), only a \
             failed or max_turns end notifies you (`[notification] child ended: …`). End your turn once every child is spawned; never \
             poll. `harness::status` gives child health; a child transcript read while its status \
             is running is partial. Children are leaves unless options.orchestrator is true. To run \
             the child in Claude Code, pass `harness: \"claude-code\"` and a `model` from \
             `harness::harnesses::models {\"harness\":\"claude-code\"}`; where the approval gate runs, the \
             person approves each such spawn, and its permission questions go to the person, never to you."
        );
    }
}
