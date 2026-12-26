//! Short texts, written by one small model, for every worker.
pub mod config;
pub mod configuration;
pub mod error;
pub mod models;
pub mod prompt;
pub mod register;
pub mod router;
pub mod title;

pub use config::WritingConfig;
pub use configuration::SharedConfig;
pub use register::register;
