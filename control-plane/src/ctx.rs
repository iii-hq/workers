//! What every function handler shares.

use std::sync::{Mutex, RwLock};

use crate::config::SharedPolicy;
use crate::store::Store;
use crate::types::RunState;

pub struct Ctx {
    pub store: Store,
    pub policy: SharedPolicy,
    state: RwLock<RunState>,
    /// `(finished at in ms, how long it took in ms)` of the last reconciliation.
    reconcile: Mutex<Option<(i64, u64)>>,
}

impl Ctx {
    pub fn new(store: Store, policy: SharedPolicy) -> Self {
        Self {
            store,
            policy,
            state: RwLock::new(RunState::Starting),
            reconcile: Mutex::new(None),
        }
    }

    pub fn state(&self) -> RunState {
        *self.state.read().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_state(&self, state: RunState) {
        *self.state.write().unwrap_or_else(|e| e.into_inner()) = state;
    }

    pub fn last_reconcile(&self) -> Option<(i64, u64)> {
        *self.reconcile.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn record_reconcile(&self, at: i64, took_ms: u64) {
        *self.reconcile.lock().unwrap_or_else(|e| e.into_inner()) = Some((at, took_ms));
    }
}
