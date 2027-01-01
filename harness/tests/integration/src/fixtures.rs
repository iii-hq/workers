//! Scenario compilation, validation, and selection over the code registry
//! in [`crate::scenarios`].
//!
//! Every authoring defect the type system cannot reject is reported before
//! the stack starts. The public facade preserves the original `fixtures` API
//! while keeping each responsibility in a focused module.

mod discovery;
mod loading;

pub use discovery::scenario_fixtures;
pub use loading::{
    ACP_SIDE_CHAT_ACTION, ANSWER_RACE_ACTION, CALL_WHEN_PARKED_ACTION, FORK_ACTION, GATE_ACTION,
    MERGE_FORK_ACTION, OBSERVE_ACTION, ProbeAction, SIDE_CHAT_ACTION, ScenarioFixture,
    ScenarioIntervention, SetupCall, StandInFunction,
};

#[cfg(test)]
mod tests;
