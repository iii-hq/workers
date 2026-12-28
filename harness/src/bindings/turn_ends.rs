//! Which rules wait with collected events for the turn they started to end.
//! In this process only: after a restart the binding pass looks at every rule
//! that has collected something ([`super::expiry`]).
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Clone, Default)]
pub struct TurnEnds {
    by_session: Arc<Mutex<HashMap<String, BTreeSet<String>>>>,
}

impl TurnEnds {
    fn waiting(&self) -> MutexGuard<'_, HashMap<String, BTreeSet<String>>> {
        self.by_session.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn wait(&self, session_id: &str, binding_id: &str) {
        let mut waiting = self.waiting();
        let bindings = waiting.entry(session_id.to_string()).or_default();
        bindings.insert(binding_id.to_string());
    }

    pub fn waits(&self, session_id: &str, binding_id: &str) -> bool {
        self.waiting()
            .get(session_id)
            .is_some_and(|bindings| bindings.contains(binding_id))
    }

    pub fn stop_waiting(&self, session_id: &str, binding_id: &str) {
        let mut waiting = self.waiting();
        if let Some(bindings) = waiting.get_mut(session_id) {
            bindings.remove(binding_id);
            if bindings.is_empty() {
                waiting.remove(session_id);
            }
        }
    }

    /// The bindings that waited for a turn of `session_id`; they wait no more.
    pub fn ended(&self, session_id: &str) -> BTreeSet<String> {
        self.waiting().remove(session_id).unwrap_or_default()
    }
}
