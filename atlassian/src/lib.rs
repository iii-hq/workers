//! `atlassian`: Jira for iii, as the person whose API token it has.
//!
//! Every request goes through [`connection::Atlassian`], which alone knows where a token may go: the site's own address
//! or Atlassian's gateway. No address out of an answer is ever called.
pub mod config;
pub mod configuration;
pub mod connection;
pub mod error;
pub mod functions;
pub mod secret;
pub mod status;
pub mod vault;

/// The SDK records what every handler gets and answers as span events. Other people's issues go through this worker's
/// handlers and tokens through its calls, so it records none of it.
///
/// # Safety
/// The entire process must be single-threaded.
pub unsafe fn disable_trace_payloads() {
    // SAFETY: the caller guarantees the process is single-threaded.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
}
