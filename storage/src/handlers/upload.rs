//! Relay upload sessions: `storage::uploadStart`, `storage::uploadChunk`,
//! `storage::uploadFinish` and `storage::uploadAbort`.
//!
//! A client that cannot reach the provider (or the local listener) itself
//! sends an object through the worker in ordered chunks of at most
//! [`CHUNK_BYTES`]. The bytes go to the provider as they arrive: a pending
//! file in a local bucket, a multipart upload on S3 and R2 (parts buffered
//! to at least 8 MiB, at most 64 MiB), a resumable session on GCS. Nothing
//! is visible at the key before `uploadFinish`.
//!
//! A session is a bearer capability: whoever holds its `upload_id` (128
//! random bits) can send its chunks, finish or abort it. It ends when no
//! byte arrived for [`RelayLimits::idle`] ([`RelayLimits::idle_empty`]
//! before the first byte), when its bucket is removed, changed or made
//! read-only, and when the worker stops; what it staged is removed.
//! [`RelayLimits`] also caps the open sessions and the memory their
//! buffers may hold together.

use super::{AppState, IfNoneMatch, decoded_len, ensure_absent, err_to_str, validate_key};
use crate::backend::{BackendError, RELAY_WRITE_MAX, RelayUpload, RelayUploadReq};
use crate::config::WorkerConfig;
use crate::error::{StorageError, backend_error_to_storage};
use crate::fx::UploadSessions;
use crate::uri::object_uri;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{DateTime, Utc};
use futures_util::future::join_all;
use iii_sdk::fx::{Delete, Fx, Read, Write};
use rand::RngCore;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::{Duration, Instant};

/// The largest chunk `storage::uploadChunk` takes, decoded.
pub const CHUNK_BYTES: u64 = RELAY_WRITE_MAX;
/// How long the end of a session is remembered: a finish sent again gets its
/// answer, a call naming a session the worker ended is told why.
const SETTLED_KEPT: Duration = Duration::from_secs(10 * 60);
/// How often idle sessions are looked for.
const SWEEP_EVERY: Duration = Duration::from_secs(30);
/// How long a provider has to remove what an upload staged: one that never
/// answers must not keep the session's slot, nor hold the sweep up.
const ABORT_WITHIN: Duration = Duration::from_secs(60);
/// How long the worker goes on asking for what a provider did not remove.
const LEFTOVER_KEPT: Duration = Duration::from_secs(60 * 60);
/// The most uploads it keeps asking for: past it, the oldest is given up.
const LEFTOVERS_MAX: usize = 1024;

/// The limits on relay upload sessions (`--relay-max-sessions`,
/// `--relay-memory-mib`).
#[derive(Debug, Clone, Copy)]
pub struct RelayLimits {
    /// The most sessions open at once.
    pub max_sessions: usize,
    /// The most memory the open sessions' buffers may hold together.
    pub memory_bytes: u64,
    /// A session ends when no byte arrived for this long.
    pub idle: Duration,
    /// ... or for this long before its first byte.
    pub idle_empty: Duration,
}

impl Default for RelayLimits {
    fn default() -> Self {
        Self {
            max_sessions: 32,
            memory_bytes: 512 * 1024 * 1024,
            idle: Duration::from_secs(60 * 60),
            idle_empty: Duration::from_secs(5 * 60),
        }
    }
}

/// The relay upload sessions: the open ones and, for a while, how the others
/// ended.
#[derive(Default)]
pub struct Sessions {
    limits: RelayLimits,
    table: Mutex<Table>,
    /// Bytes the open sessions' buffers may hold, together.
    reserved: Arc<AtomicU64>,
    /// Every `storage::uploadStart` holds the read side until its session is
    /// in the table or its upload is given up: [`Sessions::shutdown`] waits
    /// for them.
    starts: tokio::sync::RwLock<()>,
    /// The uploads that were given up, from then until their provider
    /// removed what they staged.
    leftovers: Mutex<Vec<Arc<Leftover>>>,
}

struct Leftover {
    bucket: String,
    since: Instant,
    /// Held while the provider is asked.
    upload: tokio::sync::Mutex<Box<dyn RelayUpload>>,
}

/// Why what an upload staged is still there.
enum NotRemoved {
    Refused(BackendError),
    NoAnswer,
}

impl std::fmt::Display for NotRemoved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(error) => write!(f, "{error}"),
            Self::NoAnswer => f.write_str("the provider did not answer"),
        }
    }
}

#[derive(Default)]
struct Table {
    /// The worker is stopping: no session opens any more.
    closed: bool,
    /// A session stays here until it is over for good, a finish or an abort
    /// under way included: whoever finds it waits for its lock.
    open: HashMap<String, Arc<Entry>>,
    /// How sessions ended, for [`SETTLED_KEPT`].
    settled: HashMap<String, (Settled, Instant)>,
    /// What tells the open sessions, and the ones being started, that their
    /// bucket's configuration is no longer the one they began with.
    watches: Vec<Weak<Watch>>,
}

impl Table {
    /// Drop the answers kept past [`SETTLED_KEPT`].
    fn forget_settled(&mut self) {
        self.settled
            .retain(|_, (_, at)| at.elapsed() < SETTLED_KEPT);
    }
}

#[derive(Clone)]
enum Settled {
    /// The object was committed: a finish sent again gets the same answer.
    Finished {
        resp: FinishResp,
        /// The SHA-256 of the committed bytes, base64.
        sha256: String,
    },
    /// The worker ended the session.
    Ended { reason: EndReason, bucket: String },
}

/// Why the worker ended a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EndReason {
    ReadOnly,
    Removed,
    Changed,
    Stopping,
}

impl EndReason {
    fn error(self, upload_id: &str, bucket: &str) -> StorageError {
        let reason = match self {
            Self::ReadOnly => {
                return StorageError::BucketReadOnly {
                    bucket: bucket.to_string(),
                };
            }
            Self::Removed => format!("bucket `{bucket}` was removed"),
            Self::Changed => format!("the configuration of bucket `{bucket}` changed"),
            Self::Stopping => "the worker is stopping".to_string(),
        };
        StorageError::UploadAborted {
            upload_id: upload_id.to_string(),
            reason,
        }
    }
}

/// A bucket's configuration as a session found it. A published configuration
/// that no longer agrees marks it, for good: the same configuration coming
/// back later does not revive the session.
pub struct Watch {
    bucket: String,
    generation: Option<u64>,
    ended: OnceLock<EndReason>,
}

/// A fingerprint of `bucket`'s configuration (and, for a local bucket, of the
/// local provider's): it changes when the bucket is reconfigured. `None` when
/// the bucket is not configured.
fn generation(config: &WorkerConfig, bucket: &str) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let entry = config.buckets.get(bucket)?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(entry).ok()?.hash(&mut hasher);
    if let crate::config::BucketConfig::Local(_) = entry {
        serde_json::to_string(&config.providers.local)
            .ok()?
            .hash(&mut hasher);
    }
    Some(hasher.finish())
}

struct Entry {
    watch: Arc<Watch>,
    key: String,
    provider: &'static str,
    /// When the last byte arrived (the start, before any), and whether one
    /// did. Calls that bring no new byte do not count.
    progress: Mutex<(Instant, bool)>,
    /// Held by whatever uses the session (a chunk, a finish, an abort, the
    /// idle sweep), from its checks to its last effect.
    session: tokio::sync::Mutex<Session>,
    _memory: Reservation,
}

impl Entry {
    fn bucket(&self) -> &str {
        &self.watch.bucket
    }

    fn progress(&self) -> (Instant, bool) {
        *self.progress.lock().expect("upload session poisoned")
    }
}

struct Session {
    size: u64,
    received: u64,
    hasher: Sha256,
    /// The last chunk taken: its offset, length and SHA-256, so the same
    /// chunk sent again (an answer lost on the way) is recognized.
    last: Option<(u64, u64, [u8; 32])>,
    /// `prepare_finish` was done: a finish that found the bucket unavailable
    /// right after it is resumed from there.
    prepared: bool,
    /// `None` once the session is finished or aborted.
    upload: Option<Box<dyn RelayUpload>>,
}

/// Buffer memory a session holds against [`RelayLimits::memory_bytes`],
/// given back when the session is dropped.
struct Reservation {
    pool: Arc<AtomicU64>,
    bytes: u64,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.pool.fetch_sub(self.bytes, Ordering::SeqCst);
    }
}

/// Why a session could not be added; it is handed back.
enum NotAdded {
    Full(Box<Entry>),
    Closed(Box<Entry>),
}

impl Sessions {
    pub fn new(limits: RelayLimits) -> Self {
        Self {
            limits,
            ..Default::default()
        }
    }

    pub fn limits(&self) -> RelayLimits {
        self.limits
    }

    fn table(&self) -> MutexGuard<'_, Table> {
        self.table.lock().expect("upload sessions poisoned")
    }

    /// How long the session still has without a new byte.
    fn time_left(&self, entry: &Entry) -> Duration {
        let (at, progressed) = entry.progress();
        let limit = if progressed {
            self.limits.idle
        } else {
            self.limits.idle_empty
        };
        limit.saturating_sub(at.elapsed())
    }

    fn expired(&self, entry: &Entry) -> bool {
        self.time_left(entry).is_zero()
    }

    fn expires_at(&self, entry: &Entry) -> DateTime<Utc> {
        expires_in(self.time_left(entry))
    }

    /// Seconds until the first open session can expire (at least 1): when
    /// a slot or some memory may free up.
    fn retry_after(&self) -> u64 {
        self.table()
            .open
            .values()
            .map(|entry| self.time_left(entry))
            .min()
            .map_or(1, |wait| wait.as_secs().max(1))
    }

    /// Hold `bytes` of the memory budget, or say how long to wait.
    fn reserve(&self, bytes: u64) -> Result<Reservation, StorageError> {
        let budget = self.limits.memory_bytes;
        self.reserved
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |held| {
                held.checked_add(bytes).filter(|total| *total <= budget)
            })
            .map(|_| Reservation {
                pool: self.reserved.clone(),
                bytes,
            })
            .map_err(|_| StorageError::UploadBusy {
                budget_bytes: budget,
                needed_bytes: bytes,
                retry_after_seconds: self.retry_after(),
            })
    }

    /// Watch `bucket`, configured as `config` says. The caller holds the
    /// reconfigure gate, so no publication falls between reading `config`
    /// and the watch.
    pub(super) fn watch(&self, bucket: &str, config: &WorkerConfig) -> Arc<Watch> {
        let watch = Arc::new(Watch {
            bucket: bucket.to_string(),
            generation: generation(config, bucket),
            ended: OnceLock::new(),
        });
        let mut table = self.table();
        table.watches.retain(|watch| watch.strong_count() > 0);
        table.watches.push(Arc::downgrade(&watch));
        watch
    }

    /// End the sessions (open or being started) of every bucket `config`
    /// removes, changes or makes read-only, and say whether there were any.
    /// Called while `config` is published, under the reconfigure gate; what
    /// they staged is removed by [`Sessions::abort_invalidated`].
    pub fn invalidate(&self, config: &WorkerConfig) -> bool {
        let watches: Vec<Arc<Watch>> = {
            let mut table = self.table();
            table.watches.retain(|watch| watch.strong_count() > 0);
            table.watches.iter().filter_map(Weak::upgrade).collect()
        };
        let mut any = false;
        for watch in watches {
            let now = generation(config, &watch.bucket);
            if now == watch.generation {
                continue;
            }
            let reason = match config.buckets.get(&watch.bucket) {
                Some(bucket) if bucket.read_only() => EndReason::ReadOnly,
                None if !config.invalid.contains_key(&watch.bucket) => EndReason::Removed,
                _ => EndReason::Changed,
            };
            any |= watch.ended.set(reason).is_ok();
        }
        any
    }

    /// Adds the session, or hands it back when the cap is reached or the
    /// worker is stopping.
    fn add_session(&self, id: String, entry: Box<Entry>) -> Result<Arc<Entry>, NotAdded> {
        let mut table = self.table();
        if table.closed {
            return Err(NotAdded::Closed(entry));
        }
        if table.open.len() >= self.limits.max_sessions {
            return Err(NotAdded::Full(entry));
        }
        let entry: Arc<Entry> = Arc::from(entry);
        table
            .open
            .insert(id, entry.clone())
            .fx::<Write<UploadSessions>>();
        Ok(entry)
    }

    /// How many sessions are open.
    pub fn open_count(&self) -> usize {
        self.table().open.len()
    }

    fn closed(&self) -> bool {
        self.table().closed
    }

    /// Not settled yet. Asked under the session's lock, the answer holds
    /// until it is released.
    fn is_open(&self, id: &str) -> bool {
        self.table().open.contains_key(id)
    }

    fn find_session(&self, id: &str) -> Option<Arc<Entry>> {
        self.table()
            .open
            .get(id)
            .cloned()
            .fx::<Read<UploadSessions>>()
    }

    fn entries(&self) -> Vec<(String, Arc<Entry>)> {
        self.table()
            .open
            .iter()
            .map(|(id, entry)| (id.clone(), entry.clone()))
            .collect()
    }

    /// The session is over: from open to settled at once, so whoever asks
    /// finds one or the other.
    fn settle(&self, id: &str, how: Option<Settled>) {
        let mut table = self.table();
        table.open.remove(id).fx::<Delete<UploadSessions>>();
        table.forget_settled();
        if let Some(how) = how {
            table
                .settled
                .insert(id.to_string(), (how, Instant::now()))
                .fx::<Write<UploadSessions>>();
        }
    }

    fn settled(&self, id: &str) -> Option<Settled> {
        self.table()
            .settled
            .get(id)
            .filter(|(_, at)| at.elapsed() < SETTLED_KEPT)
            .map(|(how, _)| how.clone())
            .fx::<Read<UploadSessions>>()
    }

    /// The answer to a call naming a session that is over.
    fn gone(&self, id: &str) -> StorageError {
        match self.settled(id) {
            Some(Settled::Ended { reason, bucket }) => reason.error(id, &bucket),
            _ => StorageError::UploadNotFound {
                upload_id: id.to_string(),
            },
        }
    }

    fn leftovers(&self) -> MutexGuard<'_, Vec<Arc<Leftover>>> {
        self.leftovers.lock().expect("upload leftovers poisoned")
    }

    /// Have the provider remove what `upload` staged. Until it did, whether
    /// it refuses or this call is dropped before the answer, the upload is
    /// there for [`Sessions::retry_leftovers`].
    async fn discard(&self, bucket: &str, upload: Box<dyn RelayUpload>) {
        let leftover = Arc::new(Leftover {
            bucket: bucket.to_string(),
            since: Instant::now(),
            upload: tokio::sync::Mutex::new(upload),
        });
        {
            let mut leftovers = self.leftovers();
            if leftovers.len() >= LEFTOVERS_MAX {
                given_up(&leftovers.remove(0));
            }
            leftovers.push(leftover.clone());
        }
        if let Err(why) = self.remove_staged(&leftover).await {
            tracing::warn!(bucket, error = %why, "a relay upload's staged bytes were not removed; trying again later");
        }
    }

    /// Ask the provider, for at most [`ABORT_WITHIN`], to remove what
    /// `leftover` staged. One that was not removed goes last in line.
    async fn remove_staged(&self, leftover: &Arc<Leftover>) -> Result<(), NotRemoved> {
        let removed = {
            let mut upload = leftover.upload.lock().await;
            match tokio::time::timeout(ABORT_WITHIN, upload.relay_abort()).await {
                Ok(answer) => answer.map_err(NotRemoved::Refused),
                Err(_) => Err(NotRemoved::NoAnswer),
            }
        };
        let mut leftovers = self.leftovers();
        if let Some(at) = leftovers.iter().position(|one| Arc::ptr_eq(one, leftover)) {
            let leftover = leftovers.remove(at);
            if removed.is_err() {
                leftovers.push(leftover);
            }
        }
        removed
    }

    /// Ask again for what the providers did not remove, for
    /// [`LEFTOVER_KEPT`]; returns how many are left. One at a time for each
    /// bucket, and no more this time for one whose provider does not answer.
    pub async fn retry_leftovers(&self) -> usize {
        let mut buckets: HashMap<String, Vec<Arc<Leftover>>> = HashMap::new();
        for leftover in self.leftovers().iter() {
            let bucket = buckets.entry(leftover.bucket.clone()).or_default();
            bucket.push(leftover.clone());
        }
        join_all(buckets.into_values().map(|leftovers| async move {
            for leftover in leftovers {
                if let Err(NotRemoved::NoAnswer) = self.remove_staged(&leftover).await {
                    break;
                }
            }
        }))
        .await;
        let mut leftovers = self.leftovers();
        leftovers.retain(|leftover| {
            let keep = leftover.since.elapsed() < LEFTOVER_KEPT;
            if !keep {
                given_up(leftover);
            }
            keep
        });
        leftovers.len()
    }

    /// Give the upload up, then forget the session: until what it staged is
    /// removed it is found, still locked, by [`Sessions::shutdown`]. With a
    /// `reason`, later calls naming the session are told it.
    async fn end_session(
        &self,
        id: &str,
        entry: &Entry,
        session: &mut Session,
        reason: Option<EndReason>,
    ) -> StorageError {
        if let Some(upload) = session.upload.take() {
            self.discard(entry.bucket(), upload).await;
        }
        self.settle(
            id,
            reason.map(|reason| Settled::Ended {
                reason,
                bucket: entry.bucket().to_string(),
            }),
        );
        self.gone(id)
    }

    /// Why the session cannot go on, whatever its bucket's state: the worker
    /// is stopping, or a published configuration ended it.
    fn over(&self, entry: &Entry) -> Option<EndReason> {
        if self.closed() {
            return Some(EndReason::Stopping);
        }
        entry.watch.ended.get().copied()
    }

    /// Abort every session that received no byte for its idle limit;
    /// returns how many.
    pub async fn abort_idle(&self) -> usize {
        self.table().forget_settled();
        let idle = self
            .entries()
            .into_iter()
            .filter(|(_, entry)| self.expired(entry));
        let ended = join_all(idle.map(|(id, entry)| async move {
            // In use (a chunk being written, a finish): not idle. What uses
            // it moves its clock or ends it.
            let Ok(mut session) = entry.session.try_lock() else {
                return false;
            };
            // A chunk may have been acknowledged, or the session settled,
            // since the look above.
            if !self.expired(&entry) || !self.is_open(&id) {
                return false;
            }
            self.end_session(&id, &entry, &mut session, None).await;
            tracing::info!(bucket = %entry.bucket(), "aborted an idle relay upload session");
            true
        }))
        .await;
        ended.into_iter().filter(|ended| *ended).count()
    }

    /// Abort the sessions [`Sessions::invalidate`] ended.
    pub async fn abort_invalidated(&self) {
        let ended = self
            .entries()
            .into_iter()
            .filter(|(_, entry)| entry.watch.ended.get().is_some());
        join_all(ended.map(|(id, entry)| async move {
            let mut session = entry.session.lock().await;
            if self.is_open(&id) {
                let reason = entry.watch.ended.get().copied();
                self.end_session(&id, &entry, &mut session, reason).await;
                tracing::info!(bucket = %entry.bucket(), "aborted a relay upload session: its bucket's configuration changed");
            }
        }))
        .await;
    }

    /// Stop: no session opens from here on, a finish that did not reach its
    /// commit is given up, and every session is aborted. Waits at most
    /// `within` for what is under way (chunks, commits, starts, aborts).
    pub async fn shutdown(&self, within: Duration) {
        self.table().closed = true;
        let drain = async {
            tokio::join!(
                // The ones being started give their upload up themselves.
                async { drop(self.starts.write().await) },
                join_all(self.entries().into_iter().map(|(id, entry)| async move {
                    let mut session = entry.session.lock().await;
                    if self.is_open(&id) {
                        self.end_session(&id, &entry, &mut session, Some(EndReason::Stopping))
                            .await;
                    }
                })),
            );
            // Once more: nobody asks after this.
            self.retry_leftovers().await
        };
        if !matches!(tokio::time::timeout(within, drain).await, Ok(0)) {
            tracing::warn!(
                "stopping before every relay upload was removed: what they staged stays at the provider"
            );
        }
    }

    /// Abort idle sessions, and ask again for what was not removed, every 30
    /// seconds for the life of the worker. Neither waits for the other.
    pub fn spawn_sweeper(self: Arc<Self>) -> tokio::task::JoinHandle<()> {
        let ticks = || {
            let mut tick = tokio::time::interval(SWEEP_EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            tick
        };
        tokio::spawn(async move {
            let idle = async {
                let mut tick = ticks();
                loop {
                    tick.tick().await;
                    self.abort_idle().await;
                }
            };
            let leftovers = async {
                let mut tick = ticks();
                loop {
                    tick.tick().await;
                    self.retry_leftovers().await;
                }
            };
            tokio::join!(idle, leftovers);
        })
    }
}

fn given_up(leftover: &Leftover) {
    tracing::warn!(bucket = %leftover.bucket, "a relay upload's staged bytes stay at the provider, until it expires them");
}

fn new_id() -> String {
    let mut bytes = [0_u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    format!("relay-{}", hex::encode(bytes))
}

/// Whether the session may go on: it ends here when a published
/// configuration, the worker stopping or its bucket gone says so. A bucket
/// configured as before but not usable right now (a secret that did not
/// resolve, an endpoint that failed its check: `BUCKET_UNAVAILABLE`) is
/// answered as such and the session stays, for the caller to retry.
async fn check_session(
    state: &AppState,
    id: &str,
    entry: &Entry,
    session: &mut Session,
) -> Result<(), StorageError> {
    let backend = state.backend(entry.bucket()).await;
    // Read after the backend: a configuration published in between counts.
    let reason = match (state.uploads.over(entry), backend) {
        (Some(reason), _) => reason,
        (None, Ok(_)) => return Ok(()),
        (None, Err(StorageError::UnknownBucket { .. })) => EndReason::Removed,
        (None, Err(error)) => return Err(error),
    };
    Err(state
        .uploads
        .end_session(id, entry, session, Some(reason))
        .await)
}

/// The session for a chunk or a finish: its turn (one call at a time), its
/// idle deadline and its bucket checked. `None` when it is over, which
/// [`Sessions::settled`] explains.
async fn enter_session<'a>(
    state: &AppState,
    id: &str,
    entry: &'a Entry,
) -> Result<Option<tokio::sync::MutexGuard<'a, Session>>, StorageError> {
    let mut session = entry.session.lock().await;
    if session.upload.is_none() {
        if !state.uploads.is_open(id) {
            return Ok(None);
        }
        // Left behind by a call dropped while it ended the session.
        let reason = state.uploads.over(entry);
        return Err(state
            .uploads
            .end_session(id, entry, &mut session, reason)
            .await);
    }
    if state.uploads.expired(entry) {
        // Past `expires_at`, whether or not the sweep has come by.
        return Err(state
            .uploads
            .end_session(id, entry, &mut session, None)
            .await);
    }
    check_session(state, id, entry, &mut session).await?;
    Ok(Some(session))
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
/// Open a relay upload of `size` bytes to `bucket`/`key`.
pub struct StartReq {
    pub bucket: String,
    pub key: String,
    /// Defaults to `application/octet-stream`.
    pub content_type: Option<String>,
    /// The object's exact size in bytes: `storage::uploadFinish` needs all
    /// of them.
    pub size: u64,
    /// `"*"`: the upload creates the object only when `key` holds none
    /// (checked at the start and, atomically, at `storage::uploadFinish`:
    /// `OBJECT_EXISTS`).
    #[serde(default)]
    pub if_none_match: Option<IfNoneMatch>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StartResp {
    /// The session's id. Whoever holds it can send, finish or abort the
    /// upload: keep it as private as the bytes.
    pub upload_id: String,
    /// The largest chunk `storage::uploadChunk` takes, decoded (8 MiB).
    pub chunk_bytes: u64,
    /// When the session ends if no byte arrives (5 minutes before the
    /// first one, an hour after; each chunk moves it).
    pub expires_at: DateTime<Utc>,
}

pub async fn upload_start(state: &AppState, req: StartReq) -> Result<StartResp, String> {
    validate_key(&req.key).map_err(err_to_str)?;
    let content_type = req
        .content_type
        .unwrap_or_else(|| "application/octet-stream".to_string());
    if content_type.trim().is_empty() || content_type.chars().any(char::is_control) {
        return Err(err_to_str(StorageError::ConfigError {
            message: "invalid request: `content_type` must be a non-empty header value".into(),
        }));
    }
    let _starting = state.uploads.starts.read().await;
    let stopping = |bucket: &str| {
        err_to_str(StorageError::BucketUnavailable {
            bucket: bucket.to_string(),
            stage: crate::material::Stage::Endpoint.wire_name(),
            message: "the storage worker is stopping; retry".into(),
        })
    };
    if state.uploads.closed() {
        return Err(stopping(&req.bucket));
    }
    let (backend, watch) = state
        .writable_watched(&req.bucket)
        .await
        .map_err(err_to_str)?;
    let limits = state.uploads.limits();
    let too_many = || {
        err_to_str(StorageError::TooManyUploads {
            limit: limits.max_sessions,
            retry_after_seconds: state.uploads.retry_after(),
        })
    };
    if state.uploads.open_count() >= limits.max_sessions {
        return Err(too_many());
    }
    let if_none_match = req.if_none_match.is_some();
    if if_none_match {
        ensure_absent(backend.as_ref(), &req.bucket, &req.key)
            .await
            .map_err(err_to_str)?;
    }
    let upload = backend
        .begin_relay_upload(RelayUploadReq {
            key: req.key.clone(),
            content_type,
            size: req.size,
            if_none_match,
        })
        .await
        .map_err(|error| {
            err_to_str(backend_error_to_storage(
                error,
                backend.provider(),
                &req.bucket,
                &req.key,
            ))
        })?;
    // What the writer buffers, and the one chunk decoded at a time.
    let needed = upload.buffer_bytes() + req.size.min(CHUNK_BYTES);
    let memory = match state.uploads.reserve(needed) {
        Ok(memory) => memory,
        Err(error) => {
            state.uploads.discard(&req.bucket, upload).await;
            return Err(err_to_str(error));
        }
    };
    let upload_id = new_id();
    let entry = Box::new(Entry {
        watch,
        key: req.key,
        provider: backend.provider(),
        progress: Mutex::new((Instant::now(), false)),
        session: tokio::sync::Mutex::new(Session {
            size: req.size,
            received: 0,
            hasher: Sha256::new(),
            last: None,
            prepared: false,
            upload: Some(upload),
        }),
        _memory: memory,
    });
    let entry = match state.uploads.add_session(upload_id.clone(), entry) {
        Ok(entry) => entry,
        Err(refused) => {
            let (entry, error) = match refused {
                NotAdded::Full(entry) => (entry, too_many()),
                NotAdded::Closed(entry) => (entry, stopping(&req.bucket)),
            };
            if let Some(upload) = entry.session.into_inner().upload {
                state.uploads.discard(&req.bucket, upload).await;
            }
            return Err(error);
        }
    };
    // A configuration published while the upload was being created looked for
    // the sessions to abort before this one was there.
    if let Some(reason) = entry.watch.ended.get().copied() {
        let mut session = entry.session.lock().await;
        let error = state
            .uploads
            .end_session(&upload_id, &entry, &mut session, Some(reason))
            .await;
        return Err(err_to_str(error));
    }
    Ok(StartResp {
        upload_id,
        chunk_bytes: CHUNK_BYTES,
        expires_at: state.uploads.expires_at(&entry),
    })
}

fn expires_in(wait: Duration) -> DateTime<Utc> {
    Utc::now() + chrono::Duration::milliseconds(wait.as_millis() as i64)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
/// Append the next bytes of a relay upload.
pub struct ChunkReq {
    pub upload_id: String,
    /// Where the chunk starts: the `received` of the previous answer. The
    /// last chunk sent again with the same bytes (its answer was lost) is
    /// answered again without being written twice.
    pub offset: u64,
    /// At most `chunk_bytes` (8 MiB) once decoded.
    pub body_base64: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ChunkResp {
    /// Bytes the session holds.
    pub received: u64,
    /// When the session ends if no further byte arrives.
    pub expires_at: DateTime<Utc>,
}

pub async fn upload_chunk(state: &AppState, req: ChunkReq) -> Result<ChunkResp, String> {
    // Exact for every body the decoder accepts, and known before decoding:
    // the body is only decoded once the session waits for just these bytes,
    // so a session holds at most one decoded chunk however many calls name
    // it at once.
    let len = decoded_len(&req.body_base64);
    if len > CHUNK_BYTES {
        return Err(err_to_str(StorageError::BodyTooLarge {
            size: len,
            cap: CHUNK_BYTES,
        }));
    }
    let id = req.upload_id.as_str();
    let gone = || err_to_str(state.uploads.gone(id));
    let entry = state.uploads.find_session(id).ok_or_else(gone)?;
    let mut session = enter_session(state, id, &entry)
        .await
        .map_err(err_to_str)?
        .ok_or_else(gone)?;
    let decode = || {
        B64.decode(&req.body_base64).map_err(|error| {
            err_to_str(StorageError::InvalidBase64 {
                reason: error.to_string(),
            })
        })
    };
    if req.offset != session.received {
        // The last chunk again, byte for byte: its answer was lost.
        if let Some((offset, last_len, digest)) = session.last
            && (offset, last_len) == (req.offset, len)
            && <[u8; 32]>::from(Sha256::digest(decode()?)) == digest
        {
            return Ok(ChunkResp {
                received: session.received,
                expires_at: state.uploads.expires_at(&entry),
            });
        }
        return Err(err_to_str(StorageError::UploadOffsetMismatch {
            upload_id: req.upload_id.clone(),
            offset: req.offset,
            received: session.received,
        }));
    }
    if session.received + len > session.size {
        return Err(err_to_str(StorageError::BodyTooLarge {
            size: session.received + len,
            cap: session.size,
        }));
    }
    let bytes = decode()?;
    if !bytes.is_empty() {
        let writer = session.upload.as_mut().expect("the session is open");
        if let Err(error) = writer.relay_write(&bytes).await {
            state
                .uploads
                .end_session(id, &entry, &mut session, None)
                .await;
            return Err(err_to_str(backend_error_to_storage(
                error,
                entry.provider,
                entry.bucket(),
                &entry.key,
            )));
        }
        session.hasher.update(&bytes);
        session.last = Some((session.received, len, Sha256::digest(&bytes).into()));
        session.received += len;
        *entry
            .progress
            .lock()
            .expect("upload session poisoned")
            .fx::<Write<UploadSessions>>() = (Instant::now(), true);
    }
    // An empty chunk brings nothing new: the session's clock did not move.
    Ok(ChunkResp {
        received: session.received,
        expires_at: state.uploads.expires_at(&entry),
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
/// Make the bytes of a complete relay upload the object.
pub struct FinishReq {
    pub upload_id: String,
    /// The SHA-256 of the whole object, base64: checked against the bytes
    /// received before anything is committed (`CHECKSUM_MISMATCH`).
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FinishResp {
    pub etag: String,
    pub size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_id: Option<String>,
    /// `iii://storage/<bucket>/<key>`. Absent for a key no reference can
    /// name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
}

pub async fn upload_finish(state: &AppState, req: FinishReq) -> Result<FinishResp, String> {
    if let Some(sha256) = &req.sha256
        && !B64
            .decode(sha256)
            .is_ok_and(|digest| digest.len() == 32 && B64.encode(&digest) == *sha256)
    {
        return Err(err_to_str(StorageError::ConfigError {
            message: "invalid request: `sha256` must be the base64 SHA-256 of the object".into(),
        }));
    }
    let id = req.upload_id.as_str();
    let mismatch = |actual: &str| {
        let expected = req.sha256.as_ref().filter(|sha256| *sha256 != actual)?;
        Some(err_to_str(StorageError::ChecksumMismatch {
            upload_id: id.to_string(),
            expected: expected.clone(),
            actual: actual.to_string(),
        }))
    };
    // Over already: a finish sent again, or one that waited here for the
    // first to settle.
    let settled = || match state.uploads.settled(id) {
        Some(Settled::Finished { resp, sha256 }) => match mismatch(&sha256) {
            Some(error) => Err(error),
            None => Ok(resp),
        },
        _ => Err(err_to_str(state.uploads.gone(id))),
    };
    let Some(entry) = state.uploads.find_session(id) else {
        return settled();
    };
    let Some(mut session) = enter_session(state, id, &entry).await.map_err(err_to_str)? else {
        return settled();
    };
    if session.received < session.size {
        return Err(err_to_str(StorageError::UploadIncomplete {
            upload_id: req.upload_id.clone(),
            received: session.received,
            size: session.size,
        }));
    }
    let sha256 = B64.encode(session.hasher.clone().finalize());
    if let Some(error) = mismatch(&sha256) {
        state
            .uploads
            .end_session(id, &entry, &mut session, None)
            .await;
        return Err(error);
    }
    let provider_error = |error| {
        err_to_str(backend_error_to_storage(
            error,
            entry.provider,
            entry.bucket(),
            &entry.key,
        ))
    };
    // Send all but the commit (S3/R2: the last part), then check the bucket
    // once more right before committing: only the commit request itself
    // can race a change (local buckets check under the commit lock).
    if !session.prepared {
        let writer = session.upload.as_mut().expect("the session is open");
        if let Err(error) = writer.prepare_finish().await {
            state
                .uploads
                .end_session(id, &entry, &mut session, None)
                .await;
            return Err(provider_error(error));
        }
        session.prepared = true;
    }
    // Unavailable for now: the session stays as prepared, for a finish sent
    // again to commit.
    check_session(state, id, &entry, &mut session)
        .await
        .map_err(err_to_str)?;
    let writer = session.upload.as_mut().expect("the session is open");
    match writer.relay_finish().await {
        Ok(done) => {
            session.upload = None;
            let resp = FinishResp {
                etag: done.etag,
                size: done.size,
                version_id: done.version_id,
                uri: object_uri(entry.bucket(), &entry.key),
            };
            state.uploads.settle(
                id,
                Some(Settled::Finished {
                    resp: resp.clone(),
                    sha256,
                }),
            );
            Ok(resp)
        }
        Err(error) => {
            state
                .uploads
                .end_session(id, &entry, &mut session, None)
                .await;
            Err(provider_error(error))
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AbortReq {
    pub upload_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AbortResp {
    /// True when an open session was aborted; false when there was none
    /// (already finished, aborted or expired).
    pub aborted: bool,
}

pub async fn upload_abort(state: &AppState, req: AbortReq) -> Result<AbortResp, String> {
    let Some(entry) = state.uploads.find_session(&req.upload_id) else {
        return Ok(AbortResp { aborted: false });
    };
    // Waits for a chunk or a finish under way: a finish that commits first
    // leaves nothing to abort.
    let mut session = entry.session.lock().await;
    let aborted = session.upload.is_some();
    if state.uploads.is_open(&req.upload_id) {
        state
            .uploads
            .end_session(&req.upload_id, &entry, &mut session, None)
            .await;
    }
    Ok(AbortResp { aborted })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::backend::mock::{Hold, MockBackend, MockCall};
    use serde_json::json;

    fn state() -> (AppState, Arc<MockBackend>) {
        limited(RelayLimits::default())
    }

    fn limited(limits: RelayLimits) -> (AppState, Arc<MockBackend>) {
        let mock = Arc::new(MockBackend::default());
        let backends = HashMap::from([("files".to_string(), mock.clone() as Arc<dyn Backend>)]);
        (AppState::new(backends).with_relay_limits(limits), mock)
    }

    /// Publish a configuration, as `StorageRuntime` does.
    async fn configure(state: &AppState, yaml: &str) {
        let config = WorkerConfig::from_yaml(yaml).unwrap();
        let _publish = state.reconfigure_gate.write().await;
        state.uploads.invalidate(&config);
        state.catalog.write().await.config = config;
    }

    const LOCAL: &str = "buckets:\n  files:\n    provider: local\n";
    const REMOVED: &str = "buckets:\n  other:\n    provider: local\n";
    const READ_ONLY: &str = "buckets:\n  files:\n    provider: local\n    read_only: true\n";

    /// As if the session's last byte had arrived `ago`.
    fn age(state: &AppState, id: &str, ago: Duration) {
        let entry = state.uploads.find_session(id).unwrap();
        let mut progress = entry.progress.lock().unwrap();
        progress.0 = Instant::now().checked_sub(ago).expect("up for long enough");
    }

    fn finish_req(id: &str, sha256: Option<&[u8]>) -> FinishReq {
        FinishReq {
            upload_id: id.into(),
            sha256: sha256.map(|body| B64.encode(Sha256::digest(body))),
        }
    }

    /// The bucket could not be built this time: same configuration, a secret
    /// that did not resolve.
    async fn unavailable(state: &AppState) -> Arc<dyn Backend> {
        let backend = state.backends.write().await.remove("files").unwrap();
        state.catalog.write().await.errors.insert(
            "files".into(),
            crate::material::BucketError::new(
                crate::material::Stage::Secrets,
                "secret://x did not resolve",
            ),
        );
        backend
    }

    async fn available(state: &AppState, backend: Arc<dyn Backend>) {
        state.catalog.write().await.errors.clear();
        state.backends.write().await.insert("files".into(), backend);
    }

    fn code(error: &str) -> serde_json::Value {
        serde_json::from_str(error).unwrap()
    }

    async fn open(state: &AppState, size: u64) -> String {
        upload_start(
            state,
            serde_json::from_value(json!({"bucket": "files", "key": "big.bin", "size": size}))
                .unwrap(),
        )
        .await
        .unwrap()
        .upload_id
    }

    async fn send(state: &AppState, id: &str, offset: u64, bytes: &[u8]) -> Result<u64, String> {
        upload_chunk(
            state,
            ChunkReq {
                upload_id: id.into(),
                offset,
                body_base64: B64.encode(bytes),
            },
        )
        .await
        .map(|resp| resp.received)
    }

    #[tokio::test]
    async fn chunks_in_order_then_finish_with_the_checksum() {
        let (state, mock) = state();
        let id = open(&state, 6).await;
        assert_eq!(send(&state, &id, 0, b"abc").await.unwrap(), 3);
        // The same chunk again (a lost answer): accepted once, not written.
        assert_eq!(send(&state, &id, 0, b"abc").await.unwrap(), 3);
        let error = send(&state, &id, 1, b"z").await.unwrap_err();
        assert!(error.contains("UPLOAD_OFFSET_MISMATCH") && error.contains("\"received\":3"));
        let error = upload_finish(
            &state,
            FinishReq {
                upload_id: id.clone(),
                sha256: None,
            },
        )
        .await
        .unwrap_err();
        assert!(error.contains("UPLOAD_INCOMPLETE"), "{error}");
        assert_eq!(send(&state, &id, 3, b"def").await.unwrap(), 6);
        let error = send(&state, &id, 6, b"g").await.unwrap_err();
        assert!(error.contains("BODY_TOO_LARGE"), "{error}");
        let sha256 = B64.encode(Sha256::digest(b"abcdef"));
        let done = upload_finish(
            &state,
            FinishReq {
                upload_id: id.clone(),
                sha256: Some(sha256.clone()),
            },
        )
        .await
        .unwrap();
        assert_eq!(done.size, 6);
        assert_eq!(done.uri.as_deref(), Some("iii://storage/files/big.bin"));
        assert_eq!(mock.relay.lock().unwrap().bytes, b"abcdef");
        assert!(mock.relay.lock().unwrap().finished);
        // A retried finish answers the same; the session is gone otherwise.
        let again = upload_finish(
            &state,
            FinishReq {
                upload_id: id.clone(),
                sha256: Some(sha256),
            },
        )
        .await
        .unwrap();
        assert_eq!(again.etag, done.etag);
        assert!(
            send(&state, &id, 6, b"")
                .await
                .unwrap_err()
                .contains("UPLOAD_NOT_FOUND")
        );
        assert!(
            !upload_abort(&state, AbortReq { upload_id: id })
                .await
                .unwrap()
                .aborted,
            "nothing left to abort"
        );
        assert!(mock.calls.lock().unwrap().iter().any(
            |call| matches!(call, MockCall::RelayStart(r) if r.size == 6 && !r.if_none_match)
        ));
    }

    #[tokio::test]
    async fn a_wrong_checksum_commits_nothing() {
        let (state, mock) = state();
        let id = open(&state, 3).await;
        send(&state, &id, 0, b"abc").await.unwrap();
        let error = upload_finish(
            &state,
            FinishReq {
                upload_id: id.clone(),
                sha256: Some(B64.encode(Sha256::digest(b"xyz"))),
            },
        )
        .await
        .unwrap_err();
        assert!(error.contains("CHECKSUM_MISMATCH"), "{error}");
        let relay = mock.relay.lock().unwrap();
        assert!(relay.aborted && !relay.finished);
        drop(relay);
        assert_eq!(state.uploads.open_count(), 0);
    }

    #[tokio::test]
    async fn a_taken_key_is_refused_at_the_start_and_idle_sessions_are_aborted() {
        let (state, mock) = state();
        mock.responses.lock().unwrap().head = Some(Ok(crate::backend::HeadResp {
            metadata: None,
            checksum_sha256: None,
            checksum_type: None,
            content_type: "text/plain".into(),
            cache_control: None,
            etag: "\"x\"".into(),
            last_modified: Utc::now(),
            size: 1,
        }));
        let error = upload_start(
            &state,
            serde_json::from_value(
                json!({"bucket": "files", "key": "a", "size": 1, "if_none_match": "*"}),
            )
            .unwrap(),
        )
        .await
        .unwrap_err();
        assert!(error.contains("OBJECT_EXISTS"), "{error}");
        let id = open(&state, 10).await;
        send(&state, &id, 0, b"abc").await.unwrap();
        assert_eq!(state.uploads.abort_idle().await, 0);
        age(&state, &id, state.uploads.limits().idle);
        assert_eq!(state.uploads.abort_idle().await, 1);
        assert!(mock.relay.lock().unwrap().aborted);
        assert!(
            send(&state, &id, 3, b"d")
                .await
                .unwrap_err()
                .contains("UPLOAD_NOT_FOUND")
        );
    }

    #[tokio::test]
    async fn oversized_or_malformed_chunks_are_refused() {
        let (state, _mock) = state();
        let id = open(&state, 100).await;
        let big = vec![0_u8; CHUNK_BYTES as usize + 1];
        assert!(
            send(&state, &id, 0, &big)
                .await
                .unwrap_err()
                .contains("BODY_TOO_LARGE")
        );
        let error = upload_chunk(
            &state,
            ChunkReq {
                upload_id: id.clone(),
                offset: 0,
                body_base64: "%%%".into(),
            },
        )
        .await
        .unwrap_err();
        assert!(error.contains("INVALID_BASE64"), "{error}");
        let error = upload_finish(
            &state,
            FinishReq {
                upload_id: id,
                sha256: Some("abc".into()),
            },
        )
        .await
        .unwrap_err();
        assert!(
            error.contains("CONFIG_ERROR") && error.contains("`sha256`"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn a_session_s_clock_moves_only_with_new_bytes() {
        let secs = Duration::from_secs;
        let (state, _mock) = limited(RelayLimits {
            idle_empty: secs(10),
            idle: secs(60),
            ..Default::default()
        });
        let left = |at: DateTime<Utc>| (at - Utc::now()).num_seconds();
        let post = |id: &str, offset, bytes: &[u8]| ChunkReq {
            upload_id: id.into(),
            offset,
            body_base64: B64.encode(bytes),
        };
        let empty = open(&state, 10).await;
        let busy = open(&state, 10).await;
        send(&state, &busy, 0, b"abc").await.unwrap();
        age(&state, &empty, secs(8));
        age(&state, &busy, secs(50));
        // None of these keeps a session open, nor promises that it does: an
        // empty chunk, a refused one, the last one again.
        let answer = upload_chunk(&state, post(&empty, 0, b"")).await.unwrap();
        assert!((1..=2).contains(&left(answer.expires_at)), "{answer:?}");
        send(&state, &empty, 5, b"x").await.unwrap_err();
        let answer = upload_chunk(&state, post(&busy, 0, b"abc")).await.unwrap();
        assert!((8..=10).contains(&left(answer.expires_at)), "{answer:?}");
        send(&state, &busy, 7, b"x").await.unwrap_err();
        assert_eq!(state.uploads.abort_idle().await, 0);
        // A new byte does.
        let answer = upload_chunk(&state, post(&busy, 3, b"d")).await.unwrap();
        assert!((58..=60).contains(&left(answer.expires_at)), "{answer:?}");
        age(&state, &empty, secs(10));
        assert_eq!(state.uploads.abort_idle().await, 1, "the empty session");
        age(&state, &busy, secs(60));
        assert_eq!(state.uploads.abort_idle().await, 1);
    }

    #[tokio::test]
    async fn an_expired_session_is_refused_before_the_sweep_comes_by() {
        let (state, mock) = state();
        let limits = state.uploads.limits();
        // A first byte past the deadline does not buy another hour.
        let late = open(&state, 3).await;
        age(&state, &late, limits.idle_empty);
        let error = send(&state, &late, 0, b"abc").await.unwrap_err();
        assert_eq!(code(&error)["code"], "UPLOAD_NOT_FOUND");
        assert!(mock.relay.lock().unwrap().aborted);
        // Nor is a complete upload committed.
        let whole = open(&state, 3).await;
        send(&state, &whole, 0, b"abc").await.unwrap();
        age(&state, &whole, limits.idle);
        let error = upload_finish(&state, finish_req(&whole, None))
            .await
            .unwrap_err();
        assert_eq!(code(&error)["code"], "UPLOAD_NOT_FOUND");
        let relay = mock.relay.lock().unwrap();
        assert!(relay.aborted && !relay.finished);
        drop(relay);
        assert_eq!(state.uploads.open_count(), 0);
    }

    #[tokio::test]
    async fn the_sweep_leaves_a_session_whose_chunk_is_being_written() {
        let (state, mock) = state();
        let id = open(&state, 6).await;
        let hold = Hold::default();
        mock.relay.lock().unwrap().hold_write = Some(hold.clone());
        let (sent, swept) = tokio::join!(send(&state, &id, 0, b"abc"), async {
            hold.reached().await;
            // The chunk came in time; its write outlives the deadline.
            age(&state, &id, state.uploads.limits().idle_empty);
            let swept = state.uploads.abort_idle().await;
            hold.release();
            swept
        });
        assert_eq!((sent.unwrap(), swept), (3, 0));
        mock.relay.lock().unwrap().hold_write = None;
        assert_eq!(send(&state, &id, 3, b"def").await.unwrap(), 6);
        assert!(!mock.relay.lock().unwrap().aborted);
    }

    #[tokio::test]
    async fn a_finish_sent_again_while_the_first_runs_gets_its_answer() {
        let (state, mock) = state();
        let id = open(&state, 3).await;
        send(&state, &id, 0, b"abc").await.unwrap();
        let hold = Hold::default();
        mock.relay.lock().unwrap().hold_finish = Some(hold.clone());
        let (first, again, ()) = tokio::join!(
            upload_finish(&state, finish_req(&id, None)),
            upload_finish(&state, finish_req(&id, Some(b"abc"))),
            async {
                hold.reached().await;
                assert_eq!(state.uploads.open_count(), 1, "found until it settles");
                hold.release();
            },
        );
        assert_eq!(first.unwrap().etag, again.unwrap().etag);
        assert_eq!(state.uploads.open_count(), 0);
        assert!(!mock.relay.lock().unwrap().aborted);
        // Another checksum is not what was committed, however late it comes.
        let error = upload_finish(&state, finish_req(&id, Some(b"xyz")))
            .await
            .unwrap_err();
        let error = code(&error);
        assert_eq!(error["code"], "CHECKSUM_MISMATCH", "{error}");
        assert_eq!(error["actual"], B64.encode(Sha256::digest(b"abc")));
        upload_finish(&state, finish_req(&id, Some(b"abc")))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn the_session_cap_says_when_a_slot_frees() {
        let (state, _mock) = limited(RelayLimits {
            max_sessions: 2,
            ..Default::default()
        });
        open(&state, 1).await;
        open(&state, 1).await;
        let error = upload_start(
            &state,
            serde_json::from_value(json!({"bucket": "files", "key": "c", "size": 1})).unwrap(),
        )
        .await
        .unwrap_err();
        let error = code(&error);
        assert_eq!(error["code"], "TOO_MANY_UPLOADS");
        assert_eq!(error["limit"], 2);
        let wait = error["retry_after_seconds"].as_u64().unwrap();
        assert!((1..=300).contains(&wait), "{error}");
    }

    #[tokio::test]
    async fn the_relay_memory_budget_is_shared_by_every_session() {
        const MIB: u64 = 1024 * 1024;
        let (state, mock) = limited(RelayLimits {
            memory_bytes: 100 * MIB,
            ..Default::default()
        });
        mock.relay_buffer
            .store(40 * MIB, std::sync::atomic::Ordering::SeqCst);
        let first = open(&state, 1).await;
        open(&state, 1).await;
        let error = upload_start(
            &state,
            serde_json::from_value(json!({"bucket": "files", "key": "c", "size": 1})).unwrap(),
        )
        .await
        .unwrap_err();
        let error = code(&error);
        assert_eq!(error["code"], "UPLOAD_BUSY");
        assert_eq!(error["budget_bytes"], 100 * MIB);
        // What the provider's writer buffers and the chunk being decoded.
        assert_eq!(error["needed_bytes"], 40 * MIB + 1);
        assert!(error["retry_after_seconds"].as_u64().unwrap() >= 1);
        assert!(mock.relay.lock().unwrap().aborted, "the refused one");
        assert_eq!(state.uploads.open_count(), 2);
        // A session that ends gives its memory back.
        upload_abort(&state, AbortReq { upload_id: first })
            .await
            .unwrap();
        open(&state, 1).await;
    }

    #[tokio::test]
    async fn a_resent_chunk_is_taken_only_when_it_is_the_last_one_byte_for_byte() {
        let (state, mock) = state();
        let id = open(&state, 9).await;
        send(&state, &id, 0, b"abc").await.unwrap();
        let error = send(&state, &id, 0, b"xyz").await.unwrap_err();
        assert!(error.contains("UPLOAD_OFFSET_MISMATCH"), "{error}");
        assert_eq!(send(&state, &id, 0, b"abc").await.unwrap(), 3);
        assert!(send(&state, &id, 0, b"ab").await.is_err(), "another length");
        send(&state, &id, 3, b"def").await.unwrap();
        assert!(
            send(&state, &id, 0, b"abc").await.is_err(),
            "not the last chunk any more"
        );
        assert_eq!(send(&state, &id, 3, b"def").await.unwrap(), 6);
        assert_eq!(mock.relay.lock().unwrap().bytes, b"abcdef");
    }

    #[tokio::test]
    async fn a_bucket_made_read_only_ends_its_sessions() {
        let (state, mock) = state();
        configure(&state, LOCAL).await;
        let id = open(&state, 6).await;
        send(&state, &id, 0, b"abc").await.unwrap();
        configure(&state, READ_ONLY).await;
        // Every call is told why, not only the first.
        for _ in 0..2 {
            let error = send(&state, &id, 3, b"def").await.unwrap_err();
            assert_eq!(code(&error)["code"], "BUCKET_READ_ONLY");
        }
        assert!(mock.relay.lock().unwrap().aborted);
        assert_eq!(mock.relay.lock().unwrap().bytes, b"abc");
        assert_eq!(state.uploads.open_count(), 0);
    }

    #[tokio::test]
    async fn a_bucket_reconfigured_or_removed_ends_its_sessions() {
        let (state, mock) = state();
        configure(&state, LOCAL).await;
        let id = open(&state, 6).await;
        send(&state, &id, 0, b"abc").await.unwrap();
        // Another bucket changing leaves the session alone.
        configure(&state, &format!("{LOCAL}  other:\n    provider: local\n")).await;
        send(&state, &id, 3, b"d").await.unwrap();
        // Its own bucket pointed at another directory ends it.
        let elsewhere = format!("{LOCAL}    bucket: elsewhere\n");
        configure(&state, &elsewhere).await;
        let error = code(&send(&state, &id, 4, b"ef").await.unwrap_err());
        assert_eq!(error["code"], "UPLOAD_ABORTED");
        assert!(error["reason"].as_str().unwrap().contains("changed"));
        assert!(mock.relay.lock().unwrap().aborted);
        // ... and so does the bucket going away, at the finish too.
        let id = open(&state, 1).await;
        send(&state, &id, 0, b"x").await.unwrap();
        configure(&state, REMOVED).await;
        let error = code(
            &upload_finish(&state, finish_req(&id, None))
                .await
                .unwrap_err(),
        );
        assert_eq!(error["code"], "UPLOAD_ABORTED");
        assert!(error["reason"].as_str().unwrap().contains("removed"));
    }

    #[tokio::test]
    async fn a_configuration_put_back_does_not_revive_the_sessions_it_ended() {
        for between in [REMOVED, READ_ONLY] {
            let (state, mock) = state();
            configure(&state, LOCAL).await;
            let id = open(&state, 3).await;
            send(&state, &id, 0, b"abc").await.unwrap();
            configure(&state, between).await;
            configure(&state, LOCAL).await;
            // Nobody called meanwhile: the slot is given back all the same.
            state.uploads.abort_invalidated().await;
            assert_eq!(state.uploads.open_count(), 0);
            assert!(mock.relay.lock().unwrap().aborted);
            let error = upload_finish(&state, finish_req(&id, None))
                .await
                .unwrap_err();
            let expected = if between == READ_ONLY {
                "BUCKET_READ_ONLY"
            } else {
                "UPLOAD_ABORTED"
            };
            assert_eq!(code(&error)["code"], expected);
        }
    }

    #[tokio::test]
    async fn a_session_started_while_its_bucket_changes_does_not_open() {
        let (state, mock) = state();
        configure(&state, LOCAL).await;
        let hold = Hold::default();
        *mock.hold_start.lock().unwrap() = Some(hold.clone());
        let (started, ()) = tokio::join!(
            upload_start(
                &state,
                serde_json::from_value(json!({"bucket": "files", "key": "a", "size": 1})).unwrap(),
            ),
            async {
                hold.reached().await;
                configure(&state, REMOVED).await;
                configure(&state, LOCAL).await;
                state.uploads.abort_invalidated().await;
                hold.release();
            },
        );
        assert_eq!(code(&started.unwrap_err())["code"], "UPLOAD_ABORTED");
        assert!(mock.relay.lock().unwrap().aborted);
        assert_eq!(state.uploads.open_count(), 0);
    }

    #[tokio::test]
    async fn a_read_only_bucket_says_so_even_while_it_is_unavailable() {
        let (state, _mock) = state();
        configure(&state, READ_ONLY).await;
        unavailable(&state).await;
        let error = state.writable("files").await.err().unwrap();
        assert!(matches!(error, StorageError::BucketReadOnly { .. }));
        let error = state.backend("files").await.err().unwrap();
        assert!(matches!(error, StorageError::BucketUnavailable { .. }));
    }

    #[tokio::test]
    async fn a_bucket_unavailable_for_now_keeps_its_sessions() {
        let (state, mock) = state();
        configure(&state, LOCAL).await;
        let id = open(&state, 6).await;
        send(&state, &id, 0, b"abc").await.unwrap();
        let backend = unavailable(&state).await;
        let error = code(&send(&state, &id, 3, b"def").await.unwrap_err());
        assert_eq!(error["code"], "BUCKET_UNAVAILABLE", "{error}");
        assert!(!mock.relay.lock().unwrap().aborted, "the session stays");
        available(&state, backend).await;
        assert_eq!(send(&state, &id, 3, b"def").await.unwrap(), 6);
        upload_finish(&state, finish_req(&id, None)).await.unwrap();
        assert_eq!(mock.relay.lock().unwrap().bytes, b"abcdef");
    }

    #[tokio::test]
    async fn a_bucket_unavailable_right_before_the_commit_keeps_the_prepared_session() {
        let (state, mock) = state();
        configure(&state, LOCAL).await;
        let id = open(&state, 3).await;
        send(&state, &id, 0, b"abc").await.unwrap();
        let hold = Hold::default();
        mock.relay.lock().unwrap().hold_prepare = Some(hold.clone());
        let (finished, backend) =
            tokio::join!(upload_finish(&state, finish_req(&id, None)), async {
                hold.reached().await;
                let backend = unavailable(&state).await;
                hold.release();
                backend
            });
        let error = code(&finished.unwrap_err());
        assert_eq!(error["code"], "BUCKET_UNAVAILABLE", "{error}");
        {
            let relay = mock.relay.lock().unwrap();
            assert!(!relay.aborted && !relay.finished);
        }
        available(&state, backend).await;
        upload_finish(&state, finish_req(&id, None)).await.unwrap();
        let relay = mock.relay.lock().unwrap();
        assert!(relay.finished && !relay.aborted);
        assert_eq!(relay.prepared, 1, "resumed from there");
    }

    #[tokio::test]
    async fn a_bucket_made_read_only_while_the_last_part_goes_is_not_committed() {
        let (state, mock) = state();
        configure(&state, LOCAL).await;
        let id = open(&state, 3).await;
        // Each relay start resets what the mock records.
        let hold = Hold::default();
        mock.relay.lock().unwrap().hold_prepare = Some(hold.clone());
        send(&state, &id, 0, b"abc").await.unwrap();
        let (finished, ()) = tokio::join!(upload_finish(&state, finish_req(&id, None)), async {
            hold.reached().await;
            configure(&state, READ_ONLY).await;
            hold.release();
        });
        let error = code(&finished.unwrap_err());
        assert_eq!(error["code"], "BUCKET_READ_ONLY", "{error}");
        let relay = mock.relay.lock().unwrap();
        assert!(relay.aborted && !relay.finished);
    }

    #[tokio::test(start_paused = true)]
    async fn an_abort_the_provider_never_answers_frees_the_slot() {
        let (state, mock) = state();
        let id = open(&state, 3).await;
        mock.relay.lock().unwrap().hold_abort = Some(Hold::default());
        age(&state, &id, state.uploads.limits().idle_empty);
        assert_eq!(state.uploads.abort_idle().await, 1);
        assert_eq!(state.uploads.open_count(), 0);
    }

    /// A session whose `storage::uploadAbort` was dropped half way.
    async fn half_aborted(state: &AppState, mock: &MockBackend) -> String {
        let id = open(state, 3).await;
        let hold = Hold::default();
        mock.relay.lock().unwrap().hold_abort = Some(hold.clone());
        tokio::select! {
            _ = upload_abort(state, AbortReq { upload_id: id.clone() }) => panic!("held"),
            () = hold.reached() => {}
        }
        assert_eq!(state.uploads.open_count(), 1);
        id
    }

    #[tokio::test]
    async fn a_session_whose_abort_was_dropped_still_ends() {
        // By the sweep.
        let (state, mock) = state();
        let id = half_aborted(&state, &mock).await;
        age(&state, &id, state.uploads.limits().idle_empty);
        state.uploads.abort_idle().await;
        assert_eq!(state.uploads.open_count(), 0);
        // What it staged is still asked for.
        mock.relay.lock().unwrap().hold_abort = None;
        assert!(!mock.relay.lock().unwrap().aborted);
        assert_eq!(state.uploads.retry_leftovers().await, 0);
        assert!(mock.relay.lock().unwrap().aborted);
        // By the next call naming it.
        let id = half_aborted(&state, &mock).await;
        let error = send(&state, &id, 0, b"abc").await.unwrap_err();
        assert_eq!(code(&error)["code"], "UPLOAD_NOT_FOUND");
        assert_eq!(state.uploads.open_count(), 0);
        // By a configuration, which says why.
        configure(&state, LOCAL).await;
        let id = half_aborted(&state, &mock).await;
        configure(&state, READ_ONLY).await;
        state.uploads.abort_invalidated().await;
        assert_eq!(state.uploads.open_count(), 0);
        let error = send(&state, &id, 0, b"abc").await.unwrap_err();
        assert_eq!(code(&error)["code"], "BUCKET_READ_ONLY");
        // By the worker stopping.
        configure(&state, LOCAL).await;
        half_aborted(&state, &mock).await;
        mock.relay.lock().unwrap().hold_abort = None;
        state.uploads.shutdown(SOON).await;
        assert_eq!(state.uploads.open_count(), 0);
        assert!(state.uploads.leftovers().is_empty());
    }

    #[tokio::test]
    async fn what_a_provider_refuses_to_remove_is_asked_for_again() {
        let (state, mock) = state();
        configure(&state, LOCAL).await;
        let id = open(&state, 3).await;
        mock.relay.lock().unwrap().refuse_aborts = 2;
        configure(&state, REMOVED).await;
        state.uploads.abort_invalidated().await;
        // The session is over and its slot free, whatever the provider said.
        assert_eq!(state.uploads.open_count(), 0);
        assert_eq!(state.uploads.reserved.load(Ordering::SeqCst), 0);
        let error = send(&state, &id, 0, b"abc").await.unwrap_err();
        assert_eq!(code(&error)["code"], "UPLOAD_ABORTED");
        assert_eq!(state.uploads.retry_leftovers().await, 1);
        assert!(!mock.relay.lock().unwrap().aborted);
        assert_eq!(state.uploads.retry_leftovers().await, 0);
        assert!(mock.relay.lock().unwrap().aborted);
    }

    #[tokio::test]
    async fn what_a_provider_keeps_refusing_to_remove_is_given_up() {
        let (state, mock) = state();
        let id = open(&state, 3).await;
        mock.relay.lock().unwrap().refuse_aborts = usize::MAX;
        upload_abort(&state, AbortReq { upload_id: id })
            .await
            .unwrap();
        assert_eq!(state.uploads.retry_leftovers().await, 1);
        let long_ago = Instant::now().checked_sub(LEFTOVER_KEPT).unwrap();
        Arc::get_mut(&mut state.uploads.leftovers()[0])
            .unwrap()
            .since = long_ago;
        assert_eq!(state.uploads.retry_leftovers().await, 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_provider_that_does_not_answer_is_asked_once_at_a_time() {
        let silent = Arc::new(MockBackend::default());
        let other = Arc::new(MockBackend::default());
        let state = AppState::new(HashMap::from([
            ("files".to_string(), silent.clone() as Arc<dyn Backend>),
            ("other".to_string(), other.clone() as Arc<dyn Backend>),
        ]));
        let mut opened = Vec::new();
        for bucket in ["files", "files", "files", "other", "other"] {
            let req = json!({ "bucket": bucket, "key": "a", "size": 3 });
            let started = upload_start(&state, serde_json::from_value(req).unwrap()).await;
            opened.push(started.unwrap().upload_id);
        }
        silent.relay.lock().unwrap().hold_abort = Some(Hold::default());
        other.relay.lock().unwrap().refuse_aborts = 3;
        for upload_id in opened {
            upload_abort(&state, AbortReq { upload_id }).await.unwrap();
        }
        // `other` refuses one more time, then removes the next one.
        let before = tokio::time::Instant::now();
        assert_eq!(state.uploads.retry_leftovers().await, 4);
        assert!(
            before.elapsed() < ABORT_WITHIN * 2,
            "{:?}",
            before.elapsed()
        );
        assert!(other.relay.lock().unwrap().aborted);
        // Answering again, everything goes at once.
        silent.relay.lock().unwrap().hold_abort = None;
        assert_eq!(state.uploads.retry_leftovers().await, 0);
    }

    #[tokio::test]
    async fn the_oldest_leftover_makes_room() {
        let (state, mock) = state();
        for _ in 0..LEFTOVERS_MAX + 1 {
            let upload_id = open(&state, 3).await;
            mock.relay.lock().unwrap().refuse_aborts = 1;
            upload_abort(&state, AbortReq { upload_id }).await.unwrap();
        }
        assert_eq!(state.uploads.leftovers().len(), LEFTOVERS_MAX);
    }

    #[tokio::test]
    async fn stopping_asks_once_more_for_what_was_not_removed() {
        let (state, mock) = state();
        let id = open(&state, 3).await;
        mock.relay.lock().unwrap().refuse_aborts = 1;
        upload_abort(&state, AbortReq { upload_id: id })
            .await
            .unwrap();
        assert!(!mock.relay.lock().unwrap().aborted);
        state.uploads.shutdown(SOON).await;
        assert!(mock.relay.lock().unwrap().aborted);
    }

    #[tokio::test]
    async fn the_sweep_forgets_how_sessions_ended_without_any_open() {
        let (state, _mock) = state();
        let id = open(&state, 3).await;
        send(&state, &id, 0, b"abc").await.unwrap();
        upload_finish(&state, finish_req(&id, None)).await.unwrap();
        state.uploads.abort_idle().await;
        assert_eq!(state.uploads.table().settled.len(), 1);
        let long_ago = Instant::now().checked_sub(SETTLED_KEPT).unwrap();
        state.uploads.table().settled.get_mut(&id).unwrap().1 = long_ago;
        state.uploads.abort_idle().await;
        assert!(state.uploads.table().settled.is_empty());
    }

    const SOON: Duration = Duration::from_secs(30);

    #[tokio::test]
    async fn stopping_aborts_the_open_sessions_and_a_finish_before_its_commit() {
        let (state, mock) = state();
        let id = open(&state, 3).await;
        send(&state, &id, 0, b"abc").await.unwrap();
        let hold = Hold::default();
        mock.relay.lock().unwrap().hold_prepare = Some(hold.clone());
        let (finished, (), ()) = tokio::join!(
            upload_finish(&state, finish_req(&id, None)),
            async {
                hold.reached().await;
                state.uploads.shutdown(SOON).await;
                assert!(mock.relay.lock().unwrap().aborted, "waited for");
            },
            async {
                while !state.uploads.closed() {
                    tokio::task::yield_now().await;
                }
                hold.release();
            },
        );
        let error = code(&finished.unwrap_err());
        assert_eq!(error["code"], "UPLOAD_ABORTED", "{error}");
        assert!(error["reason"].as_str().unwrap().contains("stopping"));
        assert!(!mock.relay.lock().unwrap().finished);
        assert_eq!(state.uploads.open_count(), 0);
        let error = upload_start(
            &state,
            serde_json::from_value(json!({"bucket": "files", "key": "b", "size": 1})).unwrap(),
        )
        .await
        .unwrap_err();
        assert_eq!(code(&error)["code"], "BUCKET_UNAVAILABLE", "{error}");
    }

    #[tokio::test]
    async fn stopping_waits_for_a_commit_and_for_a_session_being_started() {
        let (state, mock) = state();
        let id = open(&state, 3).await;
        send(&state, &id, 0, b"abc").await.unwrap();
        let commit = Hold::default();
        mock.relay.lock().unwrap().hold_finish = Some(commit.clone());
        let (finished, ()) = tokio::join!(upload_finish(&state, finish_req(&id, None)), async {
            commit.reached().await;
            tokio::join!(state.uploads.shutdown(SOON), async { commit.release() });
        });
        finished.expect("committed before the worker stopped");

        let (state, mock) = super::tests::state();
        let creating = Hold::default();
        *mock.hold_start.lock().unwrap() = Some(creating.clone());
        let (started, ()) = tokio::join!(
            upload_start(
                &state,
                serde_json::from_value(json!({"bucket": "files", "key": "a", "size": 1})).unwrap(),
            ),
            async {
                creating.reached().await;
                tokio::join!(
                    async {
                        state.uploads.shutdown(SOON).await;
                        assert!(mock.relay.lock().unwrap().aborted, "waited for");
                    },
                    async {
                        while !state.uploads.closed() {
                            tokio::task::yield_now().await;
                        }
                        creating.release();
                    },
                );
            },
        );
        assert_eq!(code(&started.unwrap_err())["code"], "BUCKET_UNAVAILABLE");
        assert_eq!(state.uploads.open_count(), 0);
    }

    #[tokio::test]
    async fn stopping_does_not_wait_forever() {
        let (state, mock) = state();
        let id = open(&state, 3).await;
        let stuck = Hold::default();
        mock.relay.lock().unwrap().hold_write = Some(stuck.clone());
        tokio::select! {
            _ = send(&state, &id, 0, b"abc") => panic!("the provider never answers"),
            () = async {
                stuck.reached().await;
                state.uploads.shutdown(Duration::from_millis(50)).await;
            } => {}
        }
    }
}
