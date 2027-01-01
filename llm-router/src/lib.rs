//! llm-router: routing, provider registry, credentials, model catalog, and the
//! failure contract — spec: tech-specs/2026-06-agentic/llm-router.md.

mod audio_duration;
pub mod catalog;
pub mod channels;
pub mod chat;
pub mod check;
pub mod config;
pub mod count_tokens;
pub mod embed;
pub mod events;
mod json_stream;
pub mod manifest;
pub mod provider_scaffold;
pub mod register;
pub mod registry;
pub mod routing;
pub mod secrets;
pub mod settings;
pub mod small;
pub mod speech;
pub mod state;
pub mod surface;
pub mod talk;
pub mod testkit;
pub mod types;
#[cfg(feature = "console-ui")]
pub mod ui;
pub mod voices;
pub mod writing;
