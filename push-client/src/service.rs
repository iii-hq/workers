//! The worker's core: what every function does, over injected parts (the
//! registration store, the queue, the relay client, the event sink, the
//! clock), so the rules are tested without an engine.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use async_trait::async_trait;

use crate::config::PushClientConfig;
use crate::relay::Relay;
use crate::store::Store;
use crate::types::{DeliverRequest, DeviceChangedEvent};

/// The most devices one engine keeps: a send fans out to each.
pub const MAX_DEVICES: usize = 64;
/// How long one delivery attempt waits on a relay's `Retry-After` before it
/// hands the message back to the queue.
pub const MAX_JOB_WAIT: Duration = Duration::from_secs(30);
/// The window of a message sent with `ttl_s: 0` ("now or never").
pub const NOW_OR_NEVER_MS: i64 = 30_000;

/// Queues one delivery.
#[async_trait]
pub trait Enqueuer: Send + Sync {
    async fn enqueue(&self, request: &DeliverRequest) -> Result<(), String>;
}

/// Where `push-client::on-device-changed` goes.
pub trait EventSink: Send + Sync {
    fn device_changed(&self, event: DeviceChangedEvent);
}

/// Epoch milliseconds.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

pub fn system_clock() -> Clock {
    Arc::new(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    })
}

pub struct PushClient {
    pub(crate) store: Arc<dyn Store>,
    pub(crate) relay: Arc<dyn Relay>,
    pub(crate) queue: Arc<dyn Enqueuer>,
    pub(crate) events: Arc<dyn EventSink>,
    config: RwLock<PushClientConfig>,
    pub(crate) clock: Clock,
    pub(crate) max_job_wait: Duration,
}

impl PushClient {
    pub fn new(
        config: PushClientConfig,
        store: Arc<dyn Store>,
        relay: Arc<dyn Relay>,
        queue: Arc<dyn Enqueuer>,
        events: Arc<dyn EventSink>,
        clock: Clock,
    ) -> Self {
        Self {
            store,
            relay,
            queue,
            events,
            config: RwLock::new(config),
            clock,
            max_job_wait: MAX_JOB_WAIT,
        }
    }

    /// A shorter wait on `Retry-After` (tests).
    pub fn with_max_job_wait(mut self, wait: Duration) -> Self {
        self.max_job_wait = wait;
        self
    }

    pub fn config(&self) -> PushClientConfig {
        self.config
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Apply a new configuration (hot reload).
    pub fn apply(&self, config: PushClientConfig) -> Result<(), String> {
        config.validate()?;
        *self.config.write().unwrap_or_else(|p| p.into_inner()) = config;
        Ok(())
    }

    pub(crate) fn now_ms(&self) -> i64 {
        (self.clock)()
    }

    /// The next revision of a device: one past `previous`, and never behind
    /// the clock, so a device removed and registered again keeps counting
    /// up.
    pub(crate) fn next_revision(&self, previous: Option<u64>) -> u64 {
        let clock = self.now_ms().max(0) as u64;
        previous.map_or(clock, |p| p.saturating_add(1)).max(clock)
    }

    pub(crate) fn request_timeout(&self) -> Duration {
        Duration::from_millis(self.config().request_timeout_ms)
    }
}

/// Keeps events in memory (tests).
#[derive(Default)]
pub struct RecordingEvents(std::sync::Mutex<Vec<DeviceChangedEvent>>);

impl RecordingEvents {
    pub fn events(&self) -> Vec<DeviceChangedEvent> {
        self.0.lock().unwrap().clone()
    }
}

impl EventSink for RecordingEvents {
    fn device_changed(&self, event: DeviceChangedEvent) {
        self.0.lock().unwrap().push(event);
    }
}

/// Keeps queued deliveries in memory (tests).
#[derive(Default)]
pub struct RecordingQueue {
    pub queued: std::sync::Mutex<Vec<DeliverRequest>>,
    pub fail: std::sync::atomic::AtomicBool,
}

impl RecordingQueue {
    pub fn take(&self) -> Vec<DeliverRequest> {
        std::mem::take(&mut *self.queued.lock().unwrap())
    }
}

#[async_trait]
impl Enqueuer for RecordingQueue {
    async fn enqueue(&self, request: &DeliverRequest) -> Result<(), String> {
        if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            return Err("queue down".into());
        }
        self.queued.lock().unwrap().push(request.clone());
        Ok(())
    }
}
