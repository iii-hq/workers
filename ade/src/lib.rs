//! `ade` worker library surface — exposed for integration tests and
//! sibling crates that want to embed parts of the worker.

pub mod allowed_workers;
pub mod assets;
pub mod cloud;
pub mod compose;
pub mod config;
pub mod configuration;
pub mod context_tracking;
pub mod conversations;
pub mod for_observer;
pub mod functions;
pub mod manifest;
pub mod onboarding;
pub mod origin;
pub mod probe;
pub mod proxy;
pub mod registrant;
pub mod server;
pub mod telemetry;
pub mod ui;
pub mod ui_assets;
pub mod ui_files;
pub mod workspace_store;

pub fn worker_name() -> &'static str {
    "ade"
}
