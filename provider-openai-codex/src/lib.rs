//! provider-openai: OpenAI Chat Completions provider behind llm-router.
//! Spec: tech-specs/2026-06-agentic/llm-router.md § The provider protocol.

pub mod accounts;
pub mod auth;
pub mod config;
pub mod count_tokens;
pub mod credential_store;
pub mod discovery;
pub mod errors;
pub mod image;
pub mod login;
pub mod manifest;
pub mod oauth;
pub mod reasoning;
pub mod register;
pub mod request;
pub mod router_client;
pub mod session;
pub mod sse;
pub mod state;
pub mod stream_fn;
pub mod surface;
pub mod token;
#[cfg(feature = "console-ui")]
pub mod ui;
pub mod upstream;
pub mod wire;

/// The provider id — also the `provider::<id>::*` function prefix and the
/// router config slice key.
pub const PROVIDER_ID: &str = "openai-codex";

/// Millisecond timestamps for AssistantMessage frames.
#[allow(dead_code)]
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
