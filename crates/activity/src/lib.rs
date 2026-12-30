//! The shared crate of the activity provider contract (ARCHITECTURE §3.6).
//! See the README: the JSON is the contract, this crate is the Rust way to
//! speak it.

pub mod admission;
pub mod caller;
pub mod channel;
pub mod context;
pub mod ids;
pub mod notes;
pub mod process;
pub mod provider;
pub mod start_input;
#[cfg(feature = "testing")]
pub mod testing;
pub mod types;
pub mod words;

pub use admission::{
    AdmissionActivity, AdmissionDecision, AdmissionRequest, Decision, command_parts,
};
pub use caller::{CONTROL_PLANE_REFERENCE, CallerCheck, IIICLOUD_REFERENCE, caller_functions};
pub use context::{ExecutionContext, spawn, with_context};
pub use ids::activity_id;
pub use iii_sdk::Error;
pub use notes::{
    answer_entry_id, around_the_persons, harness_wrote, is_the_persons, said_by_a_worker,
    without_context, words_of_the_person, worker_note,
};
pub use process::same_process;
pub use provider::{Handlers, ProviderRuntime};
pub use start_input::validate_start_input;
pub use types::*;
pub use words::spoken;

/// Milliseconds since the epoch.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
