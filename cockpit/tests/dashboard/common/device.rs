//! A device, as the iii app's three are (`tech-specs/2026-12-home-views`,
//! "The devices"): what it last heard, what it still has to say, and what it
//! shows. Pure: `tests/dashboard/fixtures/sync.json` holds its cases, and the tests with
//! an engine check with it that the worker's answers and events are enough.

use cockpit::dashboard::kinds::Kinds;
use cockpit::dashboard::model::{Board, By, View};
use cockpit::dashboard::reduce::{Putting, reduce};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A change made here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub change_id: String,
    pub ops: Vec<Value>,
    /// The revision the worker gave it. It stays until the base gets there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<u64>,
}

/// What an event and an answer of `cockpit::dashboard::apply` have in common.
#[derive(Debug, Clone, Deserialize)]
pub struct Heard {
    pub change_id: String,
    pub prev_rev: u64,
    pub rev: u64,
    pub views: Vec<View>,
    pub order: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Device {
    /// The last board from the worker.
    pub base: Board,
    /// This device's changes that are not in the base yet, the first made
    /// first.
    pub pending: Vec<Change>,
}

impl Device {
    /// A change made here is on screen at once.
    pub fn edit(&mut self, change: Change) {
        self.pending.push(change);
    }

    /// An event, or the answer to a change. Whether to ask
    /// `cockpit::dashboard::get`: the base missed something.
    pub fn hear(&mut self, heard: &Heard) -> bool {
        if let Some(own) = self
            .pending
            .iter_mut()
            .find(|own| own.change_id == heard.change_id)
        {
            own.rev = Some(heard.rev);
        }
        if heard.rev > heard.prev_rev && heard.prev_rev == self.base.rev {
            let mut views = heard.views.clone();
            views.extend(
                std::mem::take(&mut self.base.views)
                    .into_iter()
                    .filter(|view| heard.views.iter().all(|changed| changed.id != view.id)),
            );
            views.retain(|view| heard.order.contains(&view.id));
            views.sort_by_key(|view| heard.order.iter().position(|id| *id == view.id));
            self.base.views = views;
            self.base.rev = heard.rev;
        }
        let behind = heard.rev > self.base.rev;
        self.settle();
        behind
    }

    /// The answer of `cockpit::dashboard::get`, asked when the base was at
    /// `asked_at`.
    pub fn board(&mut self, board: Board, asked_at: u64) -> bool {
        if board.rev < asked_at {
            // Another store: what this one was told is gone with the old one.
            self.pending.retain(|change| change.rev.is_none());
        } else if board.rev < self.base.rev {
            // Late: an event or an answer came first.
            return false;
        }
        self.base = board;
        self.settle();
        self.pending.iter().any(|change| change.rev.is_some())
    }

    /// The worker refused a change. Whether it is dropped: without State it is
    /// sent again later.
    pub fn refused(&mut self, change_id: &str, code: &str) -> bool {
        if code == "COCKPIT_STATE_UNAVAILABLE" {
            return false;
        }
        self.pending.retain(|change| change.change_id != change_id);
        true
    }

    /// What the base has is not pending.
    fn settle(&mut self) {
        let rev = self.base.rev;
        self.pending
            .retain(|change| change.rev.is_none_or(|its| its > rev));
    }

    /// The base with what is pending on it.
    pub fn shown(&self, by: &By, now: u64) -> Board {
        self.pending
            .iter()
            .fold(self.base.clone(), |board, change| {
                let how = Putting {
                    strict: false,
                    undo: false,
                    now,
                    by,
                    device: by.device.as_ref().map(|device| device.id.as_str()),
                    kinds: &Kinds::default(),
                    new_id: &mut || unreachable!("a device gives its ids itself"),
                };
                reduce(&board, &change.ops, how).unwrap().board
            })
    }
}
