//! provider-antigravity: the llm-router provider `antigravity`, which answers
//! chat turns by driving the Antigravity CLI (`agy acp`, Agent Client
//! Protocol) on the worker host and reuses agy's own sign-in.

pub mod accounts;
pub mod acp;
pub mod antigravity;
pub mod configuration;
pub mod frames;
pub mod mcp_stub;
pub mod prompt;
pub mod provider;
pub mod surface;
pub mod ui;

/// The router provider id: `provider::antigravity::*` and `antigravity/<model>`.
pub const PROVIDER_ID: &str = "antigravity";
/// The worker's registry name: UI asset prefix, `worker_id` and token scope.
pub const WORKER_ID: &str = "provider-antigravity";
pub const DISPLAY_NAME: &str = "Antigravity (CLI)";

/// Milliseconds since the epoch, as the router's `timestamp` and `at` fields.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// The machine agy runs on, named in status and error texts.
pub fn host() -> String {
    hostname::get()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A poisoned lock still holds usable state: every critical section here is a plain assignment.
pub(crate) fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
