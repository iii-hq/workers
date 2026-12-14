//! The worker's core: what every function does, over injected parts (the
//! registration store, the queue, the relay client, the event sink, the
//! clock), so the rules are tested without an engine.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use async_trait::async_trait;

use crate::config::PushClientConfig;
use crate::relay::Relay;
use crate::store::Store;
use crate::types::{DeliverRequest, DeviceChangedEvent, StatsResponse};

/// The most active devices one engine keeps: a send fans out to each.
pub const MAX_DEVICES: usize = 64;
/// The longest a delivery waits inline on a relay's `Retry-After`; a longer
/// one is kept in the delayed set and queued again when due.
pub const MAX_INLINE_WAIT: Duration = Duration::from_secs(1);
/// The window of a message sent with `ttl_s: 0` ("now or never").
pub const NOW_OR_NEVER_MS: i64 = 30_000;
/// The backoff after a relay that did not answer or failed: 2 s, doubling,
/// at most 5 minutes.
pub const BACKOFF_MIN_MS: i64 = 2_000;
pub const BACKOFF_MAX_MS: i64 = 300_000;
/// A dead device is removed this long after it died.
pub const DEAD_KEPT_MS: i64 = 30 * 24 * 3_600_000;
/// A posted-sequence record outlives any message it could stop (the longest
/// TTL is a day).
pub const POSTED_KEPT_MS: i64 = 25 * 3_600_000;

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

/// Delivery outcomes since this process started (`push-client::stats`).
#[derive(Default)]
pub(crate) struct Counters {
    pub sent: AtomicU64,
    pub requeued: AtomicU64,
    pub expired: AtomicU64,
    pub dropped: AtomicU64,
    pub dead: AtomicU64,
    pub superseded: AtomicU64,
}

impl Counters {
    pub fn bump(counter: &AtomicU64) -> u64 {
        counter.fetch_add(1, Ordering::Relaxed) + 1
    }
}

pub struct PushClient {
    pub(crate) store: Store,
    pub(crate) relay: Arc<dyn Relay>,
    pub(crate) queue: Arc<dyn Enqueuer>,
    pub(crate) events: Arc<dyn EventSink>,
    config: RwLock<PushClientConfig>,
    pub(crate) clock: Clock,
    pub(crate) max_inline_wait: Duration,
    seq: AtomicU64,
    pub(crate) counters: Counters,
    /// Relay base URLs that refused `idempotency_key` (a relay before the
    /// field): posted without it.
    pub(crate) no_idempotency: Mutex<HashSet<String>>,
}

impl PushClient {
    pub fn new(
        config: PushClientConfig,
        store: Store,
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
            max_inline_wait: MAX_INLINE_WAIT,
            seq: AtomicU64::new(0),
            counters: Counters::default(),
            no_idempotency: Mutex::new(HashSet::new()),
        }
    }

    /// A shorter inline wait on `Retry-After` (tests).
    pub fn with_max_inline_wait(mut self, wait: Duration) -> Self {
        self.max_inline_wait = wait;
        self
    }

    /// The next send's sequence: one past the last, and never behind the
    /// clock in microseconds, so it keeps growing across restarts.
    pub(crate) fn next_seq(&self) -> u64 {
        let floor = (self.now_ms().max(0) as u64).saturating_mul(1_000);
        let mut current = self.seq.load(Ordering::SeqCst);
        loop {
            let next = current.saturating_add(1).max(floor);
            match self
                .seq
                .compare_exchange(current, next, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return next,
                Err(actual) => current = actual,
            }
        }
    }

    /// `push-client::stats`.
    pub fn stats(&self) -> StatsResponse {
        let c = &self.counters;
        StatsResponse {
            sent: c.sent.load(Ordering::Relaxed),
            requeued: c.requeued.load(Ordering::Relaxed),
            expired: c.expired.load(Ordering::Relaxed),
            dropped: c.dropped.load(Ordering::Relaxed),
            dead: c.dead.load(Ordering::Relaxed),
            superseded: c.superseded.load(Ordering::Relaxed),
        }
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
    /// Devices whose deliveries fail to queue.
    pub fail_for: std::sync::Mutex<Vec<String>>,
}

impl RecordingQueue {
    pub fn take(&self) -> Vec<DeliverRequest> {
        std::mem::take(&mut *self.queued.lock().unwrap())
    }
}

#[async_trait]
impl Enqueuer for RecordingQueue {
    async fn enqueue(&self, request: &DeliverRequest) -> Result<(), String> {
        if self.fail.load(std::sync::atomic::Ordering::SeqCst)
            || self.fail_for.lock().unwrap().contains(&request.device_id)
        {
            return Err("queue down".into());
        }
        self.queued.lock().unwrap().push(request.clone());
        Ok(())
    }
}
