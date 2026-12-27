//! Test doubles shared by unit tests: an engine that answers calls
//! ([`FakeBus`](crate::bus::fake::FakeBus)) and creates observers.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

use crate::bus::{Bus, BusError, fake::FakeBus};
use crate::sessions::{BoxFuture, Observe, ObserveRequest, ObserverLike};

pub struct Obs {
    id: String,
    /// The engine refuses a capture that fires on nothing.
    refused: bool,
    disposed: Arc<AtomicUsize>,
}

impl ObserverLike for Obs {
    fn id(&self) -> String {
        self.id.clone()
    }
    fn state(&self) -> String {
        "active".into()
    }
    fn ready(&self) -> BoxFuture<'_, Result<(), BusError>> {
        let refused = self.refused;
        Box::pin(async move {
            match refused {
                true => Err(BusError::new("INVALID_ARGS", "captures fire on nothing")),
                false => Ok(()),
            }
        })
    }
    fn dispose(&self) -> BoxFuture<'_, ()> {
        self.disposed.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {})
    }
}

/// `FakeBus` for calls; observers `obs-1`, `obs-2`, ... that count disposals.
pub struct Engine {
    pub bus: FakeBus,
    next: AtomicUsize,
    pub disposed: Arc<AtomicUsize>,
    pub observed: std::sync::Mutex<Vec<(ObserveRequest, String)>>,
}

impl Engine {
    pub fn new(bus: FakeBus) -> Self {
        Self {
            bus,
            next: AtomicUsize::new(0),
            disposed: Arc::default(),
            observed: Default::default(),
        }
    }
}

impl Bus for Engine {
    async fn call(&self, id: &str, payload: Value, t: Option<u64>) -> Result<Value, BusError> {
        self.bus.call(id, payload, t).await
    }
    async fn call_void(&self, id: &str, payload: Value) -> Result<(), BusError> {
        self.bus.call_void(id, payload).await
    }
}

impl Observe for Engine {
    fn observe(&self, req: &ObserveRequest, target: &str) -> Box<dyn ObserverLike> {
        self.observed
            .lock()
            .unwrap()
            .push((req.clone(), target.to_string()));
        let n = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        Box::new(Obs {
            id: format!("obs-{n}"),
            refused: req.capture.as_ref().is_some_and(|names| {
                !names.is_empty() && names.iter().all(|n| n == "caller" || n == "metadata")
            }),
            disposed: self.disposed.clone(),
        })
    }
}
