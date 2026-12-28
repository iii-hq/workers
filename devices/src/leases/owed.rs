//! Giving back what nobody wants any more: a pool that can't take it now is
//! asked again until it did, or its lease must have run out.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::Leases;
use super::restart::pool_in;
use crate::pool::{Failure, Pool};

/// For so long the pool is asked to take something back. By then its lease has
/// run out anyway.
pub(super) const OWED_FOR: Duration = Duration::from_secs(60 * 60);
/// A pool that says for so long that it knows no such lease is believed. A
/// gateway hears of its computers' leases within a minute after it started.
pub(super) const UNKNOWN_FOR: Duration = Duration::from_secs(2 * 60);
/// A wish the pool lost sight of can still become a lease in this time.
pub(super) const MAY_COME_FOR: Duration = Duration::from_secs(15 * 60);

/// A lease to give back that the pool didn't take yet.
#[derive(Clone)]
pub(super) struct Owed {
    /// The pool's id in the settings.
    pub(super) pool: String,
    client: Arc<Pool>,
    pub(super) lease: String,
    since: Instant,
    /// How long "no such lease" isn't believed.
    unknown_for: Duration,
}

impl Owed {
    pub(super) fn new(pool: &str, client: &Arc<Pool>, lease: &str, unknown_for: Duration) -> Self {
        Self {
            pool: pool.to_string(),
            client: client.clone(),
            lease: lease.to_string(),
            since: Instant::now(),
            unknown_for,
        }
    }
}

impl Leases {
    pub(super) fn owe(&self, id: &str, lease: &str, client: &Arc<Pool>, unknown_for: Duration) {
        let mut state = self.state();
        let owed = Owed::new(pool_in(id), client, lease, unknown_for);
        state.owed.push(owed);
        self.write_down(&state);
    }

    /// Give back what is owed. What the pool doesn't take now, it is asked to
    /// take at the next look.
    pub(super) async fn settle(&self) {
        let owed = self.state().owed.clone();
        for one in owed {
            let back = one.client.release(&one.lease).await;
            let done = match back {
                Ok(()) | Err(Failure::LeaseEnded | Failure::NoToken(_)) => true,
                Err(Failure::Unknown) => one.since.elapsed() >= one.unknown_for,
                Err(error) => {
                    tracing::warn!(%error, "a device nobody wants was not given back yet");
                    one.since.elapsed() >= OWED_FOR
                }
            };
            if done {
                let mut state = self.state();
                state.owed.retain(|o| o.lease != one.lease);
                self.write_down(&state);
            }
        }
    }

    /// Every device of the pools `gone` names goes back.
    pub(super) fn leave(&self, gone: impl Fn(&str) -> bool) {
        let mut state = self.state();
        for coming in state.coming.values_mut().filter(|c| gone(&c.pool)) {
            coming.unwanted = true;
        }
        state.before.retain(|_, note| !gone(&note.pool));
        let left: Vec<String> = state
            .held
            .iter()
            .filter(|(_, h)| gone(&h.pool))
            .map(|(id, _)| id.clone())
            .collect();
        for id in &left {
            if let Some(held) = state.held.remove(id) {
                let owed = Owed::new(&held.pool, &held.client, &held.lease.id, UNKNOWN_FOR);
                state.owed.push(owed);
            }
            let why = "its pool or that pool's token was taken out of the settings";
            state
                .gone
                .insert(id.clone(), (why.to_string(), Instant::now()));
        }
        if left.is_empty() {
            return;
        }
        self.write_down(&state);
        drop(state);
        for id in left {
            (self.tell)(&id);
        }
    }
}
