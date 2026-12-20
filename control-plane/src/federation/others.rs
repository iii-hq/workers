//! The person's other machines, counted by iii cloud and sent down the
//! worker's stream (company view addendum G1.10, D72). Only counts come in,
//! nothing goes out, and they live in memory: a restart waits for the next
//! event.

use std::sync::Mutex;

use iii_activity::{CallerCheck, IIICLOUD_REFERENCE, now_ms};
use iii_sdk::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ctx::Ctx;

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub struct OthersRequest {
    /// The person's other linked machines.
    pub machines: u32,
    /// How many of them have an item open in their last view.
    pub needing_you: u32,
}

/// What `summary::get` shows as `other_machines`.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema, PartialEq, Eq)]
pub struct OtherMachines {
    pub machines: u32,
    pub needing_you: u32,
    /// When iii cloud sent it, in Unix milliseconds.
    pub at: i64,
}

#[derive(Debug, Default)]
pub struct State {
    last: Mutex<Option<OtherMachines>>,
}

impl State {
    /// `None` without a link, or without other machines.
    pub fn current(&self) -> Option<OtherMachines> {
        self.last
            .lock()
            .ok()
            .and_then(|last| *last)
            .filter(|o| o.machines > 0)
    }

    pub fn set(&self, request: OthersRequest, at: i64) {
        if let Ok(mut last) = self.last.lock() {
            *last = Some(OtherMachines {
                machines: request.machines,
                needing_you: request.needing_you.min(request.machines),
                at,
            });
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct OthersResponse {
    pub applied: bool,
}

/// `control-plane::federation::others`: only the `iii-cloud` worker.
pub async fn others(ctx: &Ctx, request: OthersRequest) -> Result<OthersResponse, Error> {
    CallerCheck::new(IIICLOUD_REFERENCE)
        .require(&ctx.iii)
        .await?;
    ctx.others.set(request, now_ms());
    Ok(OthersResponse { applied: true })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_other_machine_is_nothing_to_show_and_needing_you_never_exceeds_them() {
        let state = State::default();
        assert_eq!(state.current(), None);
        state.set(
            OthersRequest {
                machines: 2,
                needing_you: 5,
            },
            10,
        );
        assert_eq!(
            state.current(),
            Some(OtherMachines {
                machines: 2,
                needing_you: 2,
                at: 10
            })
        );
        state.set(
            OthersRequest {
                machines: 0,
                needing_you: 0,
            },
            20,
        );
        assert_eq!(state.current(), None);
    }
}
