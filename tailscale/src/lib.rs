pub mod api;
pub mod config;
pub mod configuration;
pub mod functions;
pub mod guard;
pub mod manifest;
pub mod ui;

/// Turns off the payloads iii-sdk records on every handler's span
/// (`iii.invocation.input` and `iii.invocation.output`). It redacts them by
/// field name, so a key pasted into `key_id` or `description` would stay in
/// the engine's traces although the call is refused. Always, whatever the
/// environment says.
///
/// # Safety
/// The entire process must be single-threaded.
pub unsafe fn disable_trace_payloads() {
    // SAFETY: the caller guarantees the process is single-threaded.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
}
