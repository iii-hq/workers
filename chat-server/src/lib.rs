//! `chat-server`: the team chat's side that keeps things.
//!
//! - [`store`]: the SQLite file and the files people send.
//! - [`service`]: what each function does, without an engine.
//! - [`door`]: the two functions a member's machine reaches, who is behind
//!   each connection, and the calls that tell the machines what is new.
//! - [`people`]: who is active, and what people say of themselves.
//! - [`identity`]: who is on the team, from the `identity` worker.

// A lock taken in the head of an `if let` or a `match` is held to its end: what asks for it inside waits for ever.
#![warn(clippy::significant_drop_in_scrutinee)]

pub mod config;
pub mod configuration;
pub mod door;
pub mod identity;
pub mod people;
pub mod service;
pub mod store;

pub const WORKER_NAME: &str = "chat-server";

/// Milliseconds since 1970.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}
