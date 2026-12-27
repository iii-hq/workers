//! `chat-client`: the team chat on a person's machine.
//!
//! - [`store`]: what this machine keeps.
//! - [`core`]: whom and what it believes, from signatures.
//! - [`session`]: one team's chat: comes in, keeps up, sends.

pub mod core;
pub mod session;
pub mod store;

pub const WORKER_NAME: &str = "chat-client";

/// Milliseconds since 1970.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}
