//! Library facade exposing the binary's modules so integration tests
//! under `tests/` can drive them at the public-API level. Both targets
//! share source files via Cargo's two-target compile.

pub mod background;
pub mod calls;
pub mod code;
pub mod config;
pub mod configuration;
pub mod events;
pub mod exec;
pub mod exec_dispatch;
pub mod filesystem_access;
pub mod fs;
pub mod functions;
pub mod git_events;
pub mod job_events;
pub mod jobs;
mod kept_secrets;
pub mod observed;
pub mod path;
pub mod pty;
mod quiet_git;
pub mod repository;
pub mod scode;
pub mod target;
pub mod telemetry;
pub mod turn_events;
pub mod ui;
pub mod ui_state;
pub mod worktree;
