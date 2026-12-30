//! Engine-backed test bootstrap. Used by unit tests and `tests/integration.rs`.

pub mod engine;

pub use engine::{
    BootOpts, CallLog, Engine, FirstAnswer, NO_PROJECT_SESSION_ID, PROJECT_SESSION_ID,
    SLOW_SESSION_ID, TestStack, boot, call, engine_bin, hook_input, log_push, log_snapshot,
    require_engine, settle, spawn_engine, stack_unavailable, state_bin, state_get, state_set,
    wait_for, with_stack,
};
