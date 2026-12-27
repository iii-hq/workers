//! `identity`: says which person opens a connection.
//!
//! `identity::admit` is a sign-in function for a listener (`auth_function_id`
//! of the engine or of `rbac-proxy`). The client sends the ID token its
//! OpenID Connect provider issued; this worker checks the provider's
//! signature and the token's claims itself, asks whether the person may come
//! in, and gives them an id of iii's own.
//!
//! It holds no session and no token, and it guards only the listener that
//! names it.
pub mod admit;
pub mod api;
pub mod boot;
pub mod config;
pub mod configuration;
pub mod connections;
pub mod engine;
pub mod error;
pub mod files;
pub mod functions;
pub mod log;
pub mod manager;
pub mod people;
pub mod provider;
pub mod token;

pub use error::IdentityError;
pub use functions::Ctx;

/// The SDK records each handler's input and output as span events.
/// `identity::admit` receives a person's token in the headers, so this worker
/// always turns that off.
///
/// # Safety
/// The entire process must be single-threaded.
pub unsafe fn disable_trace_payloads() {
    // SAFETY: the caller guarantees the process is single-threaded.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
}
