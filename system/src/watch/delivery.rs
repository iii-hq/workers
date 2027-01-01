//! What one observer has heard. A new observer and one whose last call
//! failed can be due different news about the same shortage.

use std::time::Instant;

use super::{EVERY, OVER_AGAIN};
use crate::model::{Ended, Trouble, TroubleEvent, TroublePhase};

impl TroubleEvent {
    pub(super) fn current(at: i64, troubles: Vec<Trouble>) -> Self {
        Self::new(at, troubles, Vec::new())
    }

    fn new(at: i64, troubles: Vec<Trouble>, over: Vec<Ended>) -> Self {
        let phase = if troubles.iter().any(|t| t.phase == TroublePhase::Began) {
            TroublePhase::Began
        } else if !over.is_empty() {
            TroublePhase::Over
        } else if !troubles.is_empty() {
            TroublePhase::Ongoing
        } else {
            TroublePhase::Calm
        };
        let mut ids: Vec<_> = troubles
            .iter()
            .map(|t| t.event_id.as_str())
            .chain(over.iter().map(|t| t.event_id.as_str()))
            .collect();
        ids.sort_unstable();
        let event_id = if ids.is_empty() {
            "calm".to_string()
        } else {
            ids.join("+")
        };
        Self {
            at,
            phase,
            event_id,
            troubles,
            over,
        }
    }
}

pub(super) struct Delivery {
    /// Tells this registration from a later one with the same id.
    pub(super) number: u64,
    pub(super) first: bool,
    known: Vec<Trouble>,
    /// Sent, without an answer: perhaps heard, so its end is told too.
    unsure: Vec<Trouble>,
    pub(super) figures: Option<Instant>,
    again: Vec<(Instant, Ended)>,
}

impl Delivery {
    pub(super) fn new(number: u64, current: &[Trouble]) -> Self {
        Self {
            number,
            first: true,
            known: current.to_vec(),
            unsure: Vec::new(),
            figures: None,
            again: Vec::new(),
        }
    }

    pub(super) fn next(&self) -> Option<Instant> {
        self.figures
            .into_iter()
            .chain(self.again.iter().map(|(at, _)| *at))
            .min()
    }

    pub(super) fn event(&self, current: &TroubleEvent, now: Instant) -> Option<TroubleEvent> {
        let mut troubles = current.troubles.clone();
        let mut changed = false;
        for t in &mut troubles {
            if !self.known.iter().any(|old| old.event_id == t.event_id) {
                t.phase = TroublePhase::Began;
                changed = true;
            }
        }
        let mut over: Vec<Ended> = Vec::new();
        // A first event that never went out told nothing that could end.
        let told: &[Trouble] = if self.first { &[] } else { &self.known };
        for old in told.iter().chain(&self.unsure) {
            let listed = |id: &str| over.iter().any(|end| end.event_id == id);
            let id = old.event_id.replacen("began:", "over:", 1);
            if !troubles.iter().any(|t| t.event_id == old.event_id) && !listed(&id) {
                over.push(Ended {
                    event_id: id,
                    phase: TroublePhase::Over,
                    kind: old.kind,
                    since: old.since,
                    mount: old.mount.clone(),
                });
            }
        }
        over.extend(
            self.again
                .iter()
                .filter(|(at, _)| *at <= now)
                .map(|(_, end)| end.clone()),
        );
        if self.first || changed || !over.is_empty() || self.figures.is_some_and(|at| at <= now) {
            Some(TroubleEvent::new(current.at, troubles, over))
        } else {
            None
        }
    }

    /// Before the call: it can get through and its answer be lost.
    pub(super) fn sending(&mut self, event: &TroubleEvent) {
        for t in &event.troubles {
            if !self.unsure.iter().any(|old| old.event_id == t.event_id) {
                self.unsure.push(t.clone());
            }
        }
    }

    /// Only a successful call advances the comparison and the timers.
    pub(super) fn told(&mut self, event: &TroubleEvent, now: Instant) {
        self.first = false;
        self.unsure.clear();
        self.known.clone_from(&event.troubles);
        self.figures = (!self.known.is_empty()).then_some(now + EVERY);
        for end in &event.over {
            if let Some(i) = self.again.iter().position(|(_, e)| e == end) {
                self.again.swap_remove(i);
            } else {
                self.again.push((now + OVER_AGAIN, end.clone()));
            }
        }
    }
}
