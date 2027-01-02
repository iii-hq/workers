//! What the steps of the Rust worker stand on: its own helpers, and the program in iii in place of its library.

#[path = "../../../../../tests/common/bridge.rs"]
pub mod bridge;
#[path = "../../../../../tests/common/engine.rs"]
pub mod engine;
pub mod program;
#[path = "../../../../../tests/common/recorder.rs"]
pub mod recorder;
pub mod reload;
pub mod workers;
pub mod world;

/// The engine belongs to this run, which its caller says by naming it.
pub mod engine_guard {
    use iii_sdk::runtime::IIIConnectionState;
    use serde_json::Value;

    type Listing = Result<Value, String>;
    pub fn harness_worker_name(pid: u32) -> String {
        format!("session-manager-bdd:{pid}")
    }
    pub fn skip_after_probe(_: &str, _: IIIConnectionState, workers: &Listing) -> Option<String> {
        workers.as_ref().err().cloned()
    }
    pub fn skip_before_registering(_: &str, _: &Listing, _: &Listing) -> Option<String> {
        None
    }
    pub fn skip_after_registering(_: &str, _: &str, _: &Listing) -> Option<String> {
        None
    }
}
