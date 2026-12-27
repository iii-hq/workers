//! What this worker's traces do not hold: a memory is personal, and a trace
//! is kept for days by the engine's trace store, out of *Forget*'s reach.

/// Turns off the payloads iii-sdk records on every handler's span
/// (`iii.invocation.input` and `iii.invocation.output`): they would keep the
/// memories themselves, the questions looked for and the titles of the
/// conversations. Always, whatever the environment says.
///
/// # Safety
/// The entire process must be single-threaded.
pub unsafe fn disable_payloads() {
    // SAFETY: the caller guarantees the process is single-threaded.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
}
