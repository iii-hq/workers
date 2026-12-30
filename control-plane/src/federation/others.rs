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
    /// How many of them are off now. An older iii cloud does not say.
    #[serde(default)]
    pub offline: u32,
    /// How many items wait for the person on the ones that are on.
    #[serde(default)]
    pub waiting: u32,
}

/// What `summary::get` shows as `other_machines`.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema, PartialEq, Eq)]
pub struct OtherMachines {
    pub machines: u32,
    pub needing_you: u32,
    pub offline: u32,
    pub waiting: u32,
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

    /// Whether what `current` shows changed, the time aside.
    pub fn set(&self, request: OthersRequest, at: i64) -> bool {
        let new = OtherMachines {
            machines: request.machines,
            needing_you: request.needing_you.min(request.machines),
            offline: request.offline.min(request.machines),
            waiting: request.waiting,
            at,
        };
        let before = self.current();
        if let Ok(mut last) = self.last.lock() {
            *last = Some(new);
        }
        before.map(|o| OtherMachines { at, ..o }) != self.current()
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct OthersResponse {
    pub applied: bool,
}

/// `control-plane::federation::others`: only the `iii-cloud` worker. New counts are announced,
/// so a page that is open shows them.
pub async fn others(ctx: &Ctx, request: OthersRequest) -> Result<OthersResponse, Error> {
    CallerCheck::new(IIICLOUD_REFERENCE)
        .require(&ctx.iii)
        .await?;
    if ctx.others.set(request, now_ms()) {
        ctx.federation.announce_again();
    }
    Ok(OthersResponse { applied: true })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn counts(value: serde_json::Value) -> OthersRequest {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn the_counts_show_while_there_is_another_machine_and_say_when_they_change() {
        let state = State::default();
        assert_eq!(state.current(), None);
        let none = json!({ "machines": 0, "needing_you": 0 });
        assert!(!state.set(counts(none.clone()), 5), "nothing to show still");
        // An iii cloud that does not say which are off, nor how much waits.
        assert!(state.set(counts(json!({ "machines": 2, "needing_you": 5 })), 10));
        assert_eq!(
            state.current(),
            Some(OtherMachines {
                machines: 2,
                needing_you: 2,
                offline: 0,
                waiting: 0,
                at: 10
            })
        );
        let more = json!({ "machines": 2, "needing_you": 2, "offline": 3, "waiting": 4 });
        assert!(state.set(counts(more.clone()), 20));
        assert_eq!(
            state.current(),
            Some(OtherMachines {
                machines: 2,
                needing_you: 2,
                offline: 2,
                waiting: 4,
                at: 20
            })
        );
        assert!(!state.set(counts(more), 30), "the same counts later");
        assert_eq!(state.current().unwrap().at, 30);
        assert!(state.set(counts(none), 40));
        assert_eq!(state.current(), None);
    }
}
