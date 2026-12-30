//! Short texts, written by one small model, for every worker.
pub mod ask;
pub mod config;
pub mod configuration;
pub mod draft;
pub mod draft_prompt;
pub mod error;
pub mod everyday;
#[cfg(test)]
mod fake_router;
pub mod kinds;
pub mod models;
pub mod prompt;
pub mod register;
pub mod router;
pub mod title;
pub mod title_prompt;
pub mod ui;
pub mod usage;

pub use config::WritingConfig;
pub use configuration::SharedConfig;
pub use register::register;
