//! storage worker — public surface for the binary and tests.

pub mod backend;
pub mod binding;
pub mod config;
pub mod configuration;
pub mod error;
pub mod events;
pub mod handlers;
pub mod latest;
pub mod manifest;
pub mod material;
pub mod native_ui;
pub mod redaction;
pub mod secrets;
pub mod thumbnail;
pub mod ui;
pub mod uri;

pub fn worker_name() -> &'static str {
    "storage"
}
