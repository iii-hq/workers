pub mod accounts;
pub mod activity;
pub mod agents;
pub mod binary;
pub mod collector;
pub mod compose;
pub mod config;
pub mod configuration;
pub mod events;
pub mod functions;
pub mod install;
pub mod manifest;
pub mod model;
pub mod terminal;
pub mod tmux_cli;
pub mod transcript;
pub mod ui;

/// The process and port reader, shared with the `ide` worker.
pub use iii_processes as procs;
