//! `reader`: the page reader behind `web::fetch`.
//!
//! `web` asks `reader::web::fetch` about a link before it fetches it as usual. The reader gets the bytes through
//! `web::fetch`, sees what they are, and hands them to the worker that can read them: `pdf` or `document`. It keeps the
//! text for the next windows. Every other link is passed: `web` reads it by itself. The contract is in `web/README.md`,
//! "Page readers", and `web/contracts/page-reader`.
//!
//! The reader opens no connection of its own, reads no file format itself, and writes nothing to disk.
pub mod calls;
pub mod config;
pub mod configuration;
pub mod contract;
pub mod failure;
pub mod functions;
pub mod kinds;
pub mod read;
pub mod shelf;
pub mod status;
pub mod text;
pub mod windows;
pub mod worker;

/// The SDK records what every handler gets and answers as span events. Links and texts go through this worker's
/// handlers, so it records none of it.
///
/// # Safety
/// The entire process must be single-threaded.
pub unsafe fn disable_trace_payloads() {
    // SAFETY: the caller guarantees the process is single-threaded.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
}
