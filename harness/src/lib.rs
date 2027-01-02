//! `harness` — the thin durable turn loop that wires `session-manager`,
//! `context-manager`, and `llm-router` into an agent loop
//! (tech-specs/2026-06-agentic/harness.md).
//!
//! It owns sequencing and nothing else: take an incoming message, persist it,
//! assemble a context, stream a completion, persist the result, execute any
//! function calls, and repeat until the turn stops — as durable enqueued steps
//! so a crash resumes mid-turn.

pub mod accounts;
pub mod accounts_facade;
pub mod agent_extend;
pub mod agents;
pub mod ask;
pub mod ask_settlement;
pub mod ask_store;
pub mod autocompact;
pub mod background;
pub mod bindings;
pub mod budget;
pub mod call;
pub mod call_card;
pub mod calling_chat;
pub(crate) mod chat_folders;
pub mod chat_key;
pub mod child_report;
pub mod claude_auto_compact;
pub mod clients;
pub mod compaction;
pub mod composer_args;
pub mod conditions;
pub mod config;
pub mod configuration;
pub mod context_items;
pub(crate) mod context_path;
pub mod context_snapshot;
pub mod context_widgets;
pub mod contract;
pub mod deferred;
pub mod delegation;
pub mod deletion_events;
pub mod deps;
pub mod discovery;
pub mod engine_events;
pub mod error;
pub mod events;
pub mod file_ledger;
pub mod filesystem_grants;
pub mod filesystem_scope;
pub mod folders;
pub mod functions;
pub mod handoff;
pub mod hooks;
pub mod ids;
pub mod inflight;
pub mod json_file;
pub mod judge;
pub mod language;
pub mod limit_wait;
pub mod limits;
pub mod linked_items;
pub mod liveness;
pub mod locks;
pub mod manifest;
pub mod needs_you;
pub mod observed;
pub mod observers;
pub(crate) mod persons_client;
pub mod policy;
pub mod private_form;
pub mod project_worktrees;
pub mod projects;
pub mod prompt;
pub mod queue;
pub mod quiet_traces;
pub mod reconcile;
pub mod said;
pub mod sender_note;
pub mod session_status;
pub mod side_chat;
pub mod skills;
pub mod skip_permissions;
pub mod spawn_worktree;
pub(crate) mod stack;
pub mod state;
pub mod subagent;
pub mod subscriptions;
pub mod surface;
pub mod tell;
pub mod text;
pub mod timer;
pub mod titles;
pub mod todo;
pub(crate) mod trace_tags;
pub mod turn_compaction;
pub mod turn_loop;
pub mod turn_stopped;
pub mod types;
pub mod usage_daily;
pub mod usage_report;
pub mod window;
pub(crate) mod worktree_tidy;

/// The name this worker registers under.
pub const WORKER_NAME: &str = "harness";

/// The name the engine stamps as `caller.worker_name` on this worker's calls:
/// the SDK swaps [`WORKER_NAME`] for a supervisor-managed `III_WORKER_NAME`.
pub fn engine_worker_name() -> String {
    std::env::var("III_WORKER_NAME")
        .ok()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| WORKER_NAME.to_string())
}
