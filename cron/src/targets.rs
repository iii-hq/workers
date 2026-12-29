//! What a saved schedule may start, as an operator says at the start.

use clap::ValueEnum;

use crate::definition::{Refusal, Work, codes};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum SavedTargets {
    /// A function or an agent.
    #[default]
    Any,
    /// Agents only. What is done in a chat passes the harness's hooks; a call
    /// of the schedule's own has no chat.
    Agents,
}

impl SavedTargets {
    /// Refuses a target that no saved schedule may have here.
    pub fn check(self, target: &Work) -> Result<(), Refusal> {
        match (self, target) {
            (Self::Agents, Work::Function(target)) => Err(Refusal {
                code: codes::INVALID_TARGET,
                message: format!(
                    "saved schedules only start agents here (--saved-targets agents), so none \
                     calls {}. Give it a target.agent instead. An agent cannot save such a \
                     schedule itself: it gives a person the definition",
                    target.function_id
                ),
            }),
            (Self::Agents, Work::Agent { agent }) if agent.check_function().is_some() => Err(Refusal {
                code: codes::INVALID_TARGET,
                message: "saved schedules only start agents here (--saved-targets agents), so remove target.agent.only_if".into(),
            }),
            _ => Ok(()),
        }
    }
}
