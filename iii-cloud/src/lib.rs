//! iii-cloud: take any project to iii cloud from the harness. Sign in, check
//! the cloud plan and run the app here the way the cloud runs it, keep secret
//! values out of the agent's context, merge and deploy pinned to the plan the
//! person saw, and follow the deploy to Ready. The binary is a thin wiring
//! shim; all logic lives here so `tests/` can exercise the contract.

pub mod acts;
pub(crate) mod agent_log;
pub mod alerts;
pub mod api;
pub mod auto;
pub mod bounded;
pub(crate) mod brought;
pub mod changes;
pub mod check;
pub mod cloud;
pub mod config;
pub mod configuration;
pub mod connect;
pub mod console;
pub mod copy;
pub mod counts;
pub mod crashes;
pub mod create;
pub mod ctx;
pub mod deploy;
pub mod device;
pub mod error;
pub mod fix;
pub mod fleet;
pub mod fold;
pub mod follow;
pub mod functions;
pub mod generate;
pub mod handoff;
pub mod heard;
pub mod history;
pub mod home;
pub mod identity;
pub mod in_use;
pub mod kept;
pub mod leak;
pub mod leave;
pub mod linked;
pub mod live;
pub mod local;
pub mod measure;
pub mod minichat;
pub mod moment;
pub mod native_ui;
pub(crate) mod observed;
pub mod options;
pub mod pipe;
pub mod place;
pub mod power;
pub mod preview;
pub mod problems;
pub mod production;
pub mod project;
pub mod promote;
pub mod propose;
pub mod publish;
pub mod pull;
pub mod push;
pub(crate) mod queue;
pub mod redact;
pub mod run;
pub mod said;
pub mod screen;
pub mod secret;
pub(crate) mod seen;
pub mod sends;
pub mod settings;
pub mod snapshot;
pub mod sse;
pub mod stand;
pub mod status;
pub mod store;
pub mod taken_along;
pub mod tool;
pub mod types;
pub mod ui;
pub mod values;
pub mod veil;
pub mod verify;
pub mod version;
pub mod watch;
pub mod yaml;

/// The name this worker registers under; the vault's consumer lists match on it.
pub const WORKER_NAME: &str = "iii-cloud";

/// Turn off the SDK's recording of function inputs and outputs in spans.
/// `iii-cloud::secret::provide` receives a secret value: without this it would
/// sit in the trace as `iii.payload.json`.
///
/// # Safety
/// The entire process must be single-threaded (it sets an environment variable).
pub unsafe fn disable_trace_payloads() {
    // SAFETY: the caller guarantees the process is single-threaded.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
}
