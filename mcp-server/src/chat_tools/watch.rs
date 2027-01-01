//! What wakes a waiting tool: observers that target this worker's sink, like
//! the sessions' own, routed here by their id.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio::task::JoinSet;

use crate::sessions::{Observe, ObserveRequest, ObserverLike};

const MAX_WAITS: usize = 32;
/// How long an observer may outlive its wait if disposing it fails.
const GRACE_MS: u64 = 10_000;

struct Watched {
    function_id: String,
    wake: Arc<Notify>,
}

/// The observers of the waits running now, by observer id.
#[derive(Clone, Default)]
pub struct Waits(Arc<Mutex<Inner>>);

#[derive(Default)]
struct Inner {
    running: usize,
    observers: HashMap<String, Watched>,
}

impl Waits {
    /// Wake the wait an observation belongs to; `false` when it is no wait's.
    pub fn deliver(&self, observation: &Value) -> bool {
        let inner = self.0.lock().unwrap();
        let watched = observation["observer_id"]
            .as_str()
            .and_then(|id| inner.observers.get(id));
        match watched {
            Some(watched) if observation["function_id"] == watched.function_id.as_str() => {
                watched.wake.notify_one();
                true
            }
            _ => false,
        }
    }

    /// Watch calls of `sources` (function id, input field, its value) for at
    /// most `ms`.
    pub fn watch<O: Observe + ?Sized>(
        &self,
        observe: &O,
        sink: &str,
        sources: &[(&str, &str, &str)],
        ms: u64,
    ) -> Result<Watch, String> {
        let wake = Arc::new(Notify::new());
        let mut observers = Vec::new();
        {
            // The lock is held until each observer is recorded: a delivery
            // that races its registration waits, then finds it.
            let mut inner = self.0.lock().unwrap();
            if inner.running >= MAX_WAITS {
                return Err(format!(
                    "{MAX_WAITS} chats are being waited for already: try again shortly"
                ));
            }
            inner.running += 1;
            for (function_id, field, value) in sources {
                let field = format!("input.{field}");
                let handle: Arc<dyn ObserverLike> = Arc::from(observe.observe(
                    &ObserveRequest {
                        function_id: function_id.to_string(),
                        filters: Some(json!({ field: { "$eq": value } })),
                        args: None,
                        // That it happened is enough: nothing of the call.
                        capture: Some(Vec::new()),
                        namespace: None,
                        max_observations: None,
                        expires_in_ms: Some(ms + GRACE_MS),
                    },
                    sink,
                ));
                inner.observers.insert(
                    handle.id(),
                    Watched {
                        function_id: function_id.to_string(),
                        wake: wake.clone(),
                    },
                );
                observers.push(handle);
            }
        }
        // Each observer wakes the wait once it is in place, so the wait looks
        // again: nothing falls between its last look and the observer. One
        // that stays pending or is refused holds nothing up.
        let refused = Arc::new(Mutex::new(None));
        let mut starting = JoinSet::new();
        for observer in &observers {
            let (observer, wake) = (observer.clone(), wake.clone());
            let refused = refused.clone();
            starting.spawn(async move {
                match observer.ready().await {
                    Ok(()) => wake.notify_one(),
                    Err(e) => {
                        tracing::warn!(code = %e.code, "mcp-server: a wait for a chat runs without one of its observers: {}", e.message);
                        *refused.lock().unwrap() = Some(e.to_string());
                    }
                }
            });
        }
        Ok(Watch {
            waits: self.clone(),
            observers,
            wake,
            refused,
            _starting: starting,
        })
    }

    #[cfg(test)]
    pub fn running(&self) -> (usize, usize) {
        let inner = self.0.lock().unwrap();
        (inner.running, inner.observers.len())
    }
}

/// One wait's observers. Dropping it forgets and disposes them, also when the
/// client went away in the middle.
pub struct Watch {
    waits: Waits,
    observers: Vec<Arc<dyn ObserverLike>>,
    pub wake: Arc<Notify>,
    /// Why one of the observers is not there.
    refused: Arc<Mutex<Option<String>>>,
    _starting: JoinSet<()>,
}

impl Watch {
    /// Why the wait may not have been told in time, if so.
    pub fn refused(&self) -> Option<String> {
        self.refused.lock().unwrap().clone()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let mut inner = self.waits.0.lock().unwrap();
        inner.running -= 1;
        for observer in &self.observers {
            inner.observers.remove(&observer.id());
        }
        drop(inner);
        // In a task of its own: the answer does not wait for it.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            for observer in std::mem::take(&mut self.observers) {
                runtime.spawn(async move { observer.dispose().await });
            }
        }
    }
}
