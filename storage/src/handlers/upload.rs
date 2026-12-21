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

use super::{AppState, IfNoneMatch, ensure_absent, err_to_str, validate_key};
use crate::backend::{RELAY_WRITE_MAX, RelayUpload, RelayUploadReq};
use crate::error::{StorageError, backend_error_to_storage};
use crate::uri::object_uri;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{DateTime, Utc};
use rand::RngCore;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The largest chunk `storage::uploadChunk` takes, decoded.
pub const CHUNK_BYTES: u64 = RELAY_WRITE_MAX;
/// How long a finished session's answer stays, for a retried finish.
const FINISHED_KEPT: Duration = Duration::from_secs(10 * 60);
/// How often idle sessions are looked for.
const SWEEP_EVERY: Duration = Duration::from_secs(30);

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

/// The open relay upload sessions, by id.
#[derive(Default)]
pub struct Sessions {
    limits: RelayLimits,
    open: Mutex<HashMap<String, Arc<Entry>>>,
    finished: Mutex<HashMap<String, (FinishResp, Instant)>>,
    /// Bytes the open sessions' buffers may hold, together.
    reserved: Arc<AtomicU64>,
}

struct Entry {
    bucket: String,
    key: String,
    provider: &'static str,
    /// The bucket's configuration when the session started: a change ends
    /// the session.
    generation: Option<u64>,
    /// When the last byte arrived (the start, before any), and whether one
    /// did. Calls that bring no new byte do not count.
    progress: Mutex<(Instant, bool)>,
    session: tokio::sync::Mutex<Session>,
    _memory: Reservation,
}

struct Session {
    size: u64,
    received: u64,
    hasher: Sha256,
    /// The last chunk taken: its offset, length and SHA-256, so the same
    /// chunk sent again (an answer lost on the way) is recognized.
    last: Option<(u64, u64, [u8; 32])>,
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

    fn idle_limit(&self, progressed: bool) -> Duration {
        if progressed {
            self.limits.idle
        } else {
            self.limits.idle_empty
        }
    }

    /// Seconds until the first open session can expire (at least 1): when
    /// a slot or some memory may free up.
    fn retry_after(&self) -> u64 {
        let open = self.open.lock().expect("upload sessions poisoned");
        open.values()
            .map(|entry| {
                let (at, progressed) = *entry.progress.lock().expect("upload session poisoned");
                self.idle_limit(progressed).saturating_sub(at.elapsed())
            })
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

    /// Adds the session, or hands it back when the cap is reached.
    fn insert(&self, id: String, entry: Box<Entry>) -> Result<(), Box<Entry>> {
        let mut open = self.open.lock().expect("upload sessions poisoned");
        if open.len() >= self.limits.max_sessions {
            return Err(entry);
        }
        open.insert(id, Arc::from(entry));
        Ok(())
    }

    /// How many sessions are open.
    pub fn len(&self) -> usize {
        self.open.lock().expect("upload sessions poisoned").len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn get(&self, id: &str) -> Option<Arc<Entry>> {
        self.open
            .lock()
            .expect("upload sessions poisoned")
            .get(id)
            .cloned()
    }

    fn remove(&self, id: &str) -> Option<Arc<Entry>> {
        self.open
            .lock()
            .expect("upload sessions poisoned")
            .remove(id)
    }

    fn remember(&self, id: String, done: FinishResp) {
        let mut finished = self.finished.lock().expect("upload sessions poisoned");
        finished.retain(|_, (_, at)| at.elapsed() < FINISHED_KEPT);
        finished.insert(id, (done, Instant::now()));
    }

    fn finished(&self, id: &str) -> Option<FinishResp> {
        self.finished
            .lock()
            .expect("upload sessions poisoned")
            .get(id)
            .filter(|(_, at)| at.elapsed() < FINISHED_KEPT)
            .map(|(done, _)| done.clone())
    }

    /// Abort every session that received no byte for its idle limit;
    /// returns how many.
    pub async fn abort_idle(&self) -> usize {
        self.abort_where(|entry| {
            let (at, progressed) = *entry.progress.lock().expect("upload session poisoned");
            at.elapsed() >= self.idle_limit(progressed)
        })
        .await
    }

    /// Abort every session (worker shutdown).
    pub async fn abort_all(&self) {
        self.abort_where(|_| true).await;
    }

    async fn abort_where(&self, expired: impl Fn(&Entry) -> bool) -> usize {
        let expired: Vec<Arc<Entry>> = {
            let mut open = self.open.lock().expect("upload sessions poisoned");
            let ids: Vec<String> = open
                .iter()
                .filter(|(_, entry)| expired(entry))
                .map(|(id, _)| id.clone())
                .collect();
            ids.iter().filter_map(|id| open.remove(id)).collect()
        };
        self.finished
            .lock()
            .expect("upload sessions poisoned")
            .retain(|_, (_, at)| at.elapsed() < FINISHED_KEPT);
        let count = expired.len();
        for entry in expired {
            if let Some(mut upload) = entry.session.lock().await.upload.take() {
                upload.abort().await;
            }
            tracing::info!(bucket = %entry.bucket, "aborted an idle relay upload session");
        }
        count
    }

    /// Abort idle sessions every 30 seconds, for the life of the worker.
    pub fn spawn_sweeper(self: Arc<Self>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(SWEEP_EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                self.abort_idle().await;
            }
        })
    }
}

fn new_id() -> String {
    let mut bytes = [0_u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    format!("relay-{}", hex::encode(bytes))
}

fn not_found(upload_id: &str) -> String {
    err_to_str(StorageError::UploadNotFound {
        upload_id: upload_id.to_string(),
    })
}

/// End a session the worker can no longer complete: its bucket is
/// read-only, gone, or configured differently than when it started.
/// Why the configuration no longer lets the session complete: its bucket
/// became read-only, was removed, or was configured differently.
async fn ended_by_config(state: &AppState, upload_id: &str, entry: &Entry) -> Option<StorageError> {
    let removed = || StorageError::UploadAborted {
        upload_id: upload_id.to_string(),
        reason: format!("bucket `{}` was removed", entry.bucket),
    };
    if state.read_only(&entry.bucket).await {
        return Some(StorageError::BucketReadOnly {
            bucket: entry.bucket.clone(),
        });
    }
    let generation = state.bucket_generation(&entry.bucket).await;
    if generation.is_none() && entry.generation.is_some() {
        return Some(removed());
    }
    (generation != entry.generation).then(|| StorageError::UploadAborted {
        upload_id: upload_id.to_string(),
        reason: format!("the configuration of bucket `{}` changed", entry.bucket),
    })
}

/// End a session its bucket's configuration no longer allows. A bucket that
/// is configured as before but not usable right now (a secret that did not
/// resolve, an endpoint that failed its check: `BUCKET_UNAVAILABLE`) is
/// answered as such and the session stays, for the caller to retry.
async fn check_bucket(state: &AppState, upload_id: &str, entry: &Entry) -> Result<(), String> {
    let error = match ended_by_config(state, upload_id, entry).await {
        Some(error) => error,
        None => match state.backend(&entry.bucket).await {
            Ok(_) => return Ok(()),
            Err(StorageError::UnknownBucket { .. }) => StorageError::UploadAborted {
                upload_id: upload_id.to_string(),
                reason: format!("bucket `{}` was removed", entry.bucket),
            },
            Err(error) => return Err(err_to_str(error)),
        },
    };
    state.uploads.remove(upload_id);
    if let Some(mut upload) = entry.session.lock().await.upload.take() {
        upload.abort().await;
    }
    Err(err_to_str(error))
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

pub async fn start(state: &AppState, req: StartReq) -> Result<StartResp, String> {
    validate_key(&req.key).map_err(err_to_str)?;
    let content_type = req
        .content_type
        .unwrap_or_else(|| "application/octet-stream".to_string());
    if content_type.trim().is_empty() || content_type.chars().any(char::is_control) {
        return Err(err_to_str(StorageError::ConfigError {
            message: "invalid request: `content_type` must be a non-empty header value".into(),
        }));
    }
    let backend = state.writable(&req.bucket).await.map_err(err_to_str)?;
    let limits = state.uploads.limits();
    let too_many = || {
        err_to_str(StorageError::TooManyUploads {
            limit: limits.max_sessions,
            retry_after_seconds: state.uploads.retry_after(),
        })
    };
    if state.uploads.len() >= limits.max_sessions {
        return Err(too_many());
    }
    let if_none_match = req.if_none_match.is_some();
    if if_none_match {
        ensure_absent(backend.as_ref(), &req.bucket, &req.key)
            .await
            .map_err(err_to_str)?;
    }
    let generation = state.bucket_generation(&req.bucket).await;
    let mut upload = backend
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
    let memory = match state.uploads.reserve(upload.buffer_bytes()) {
        Ok(memory) => memory,
        Err(error) => {
            upload.abort().await;
            return Err(err_to_str(error));
        }
    };
    let upload_id = new_id();
    let entry = Box::new(Entry {
        bucket: req.bucket,
        key: req.key,
        provider: backend.provider(),
        generation,
        progress: Mutex::new((Instant::now(), false)),
        session: tokio::sync::Mutex::new(Session {
            size: req.size,
            received: 0,
            hasher: Sha256::new(),
            last: None,
            upload: Some(upload),
        }),
        _memory: memory,
    });
    if let Err(entry) = state.uploads.insert(upload_id.clone(), entry) {
        if let Some(mut upload) = entry.session.into_inner().upload {
            upload.abort().await;
        }
        return Err(too_many());
    }
    Ok(StartResp {
        upload_id,
        chunk_bytes: CHUNK_BYTES,
        expires_at: expires_in(limits.idle_empty),
    })
}

fn expires_in(wait: Duration) -> DateTime<Utc> {
    Utc::now() + chrono::Duration::seconds(wait.as_secs() as i64)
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

pub async fn chunk(state: &AppState, req: ChunkReq) -> Result<ChunkResp, String> {
    // A base64 string of length L decodes to at most 3L/4 bytes: refuse
    // before allocating when even that is too much.
    let upper = (req.body_base64.len() as u64).saturating_mul(3) / 4;
    if upper > CHUNK_BYTES + 2 {
        return Err(err_to_str(StorageError::BodyTooLarge {
            size: upper,
            cap: CHUNK_BYTES,
        }));
    }
    let bytes = B64.decode(&req.body_base64).map_err(|error| {
        err_to_str(StorageError::InvalidBase64 {
            reason: error.to_string(),
        })
    })?;
    let len = bytes.len() as u64;
    if len > CHUNK_BYTES {
        return Err(err_to_str(StorageError::BodyTooLarge {
            size: len,
            cap: CHUNK_BYTES,
        }));
    }
    let entry = state
        .uploads
        .get(&req.upload_id)
        .ok_or_else(|| not_found(&req.upload_id))?;
    check_bucket(state, &req.upload_id, &entry).await?;
    let idle = state.uploads.limits().idle;
    let mut session = entry.session.lock().await;
    let Session {
        size,
        received,
        hasher,
        last,
        upload,
    } = &mut *session;
    let Some(writer) = upload.as_mut() else {
        return Err(not_found(&req.upload_id));
    };
    if req.offset != *received {
        // The last chunk again, byte for byte: its answer was lost.
        let digest: [u8; 32] = Sha256::digest(&bytes).into();
        if *last == Some((req.offset, len, digest)) {
            return Ok(ChunkResp {
                received: *received,
                expires_at: expires_in(idle),
            });
        }
        return Err(err_to_str(StorageError::UploadOffsetMismatch {
            upload_id: req.upload_id,
            offset: req.offset,
            received: *received,
        }));
    }
    if *received + len > *size {
        return Err(err_to_str(StorageError::BodyTooLarge {
            size: *received + len,
            cap: *size,
        }));
    }
    if len == 0 {
        // Nothing new: the session's clock does not move.
        let (at, progressed) = *entry.progress.lock().expect("upload session poisoned");
        let limit = if progressed {
            idle
        } else {
            state.uploads.limits().idle_empty
        };
        return Ok(ChunkResp {
            received: *received,
            expires_at: Utc::now()
                + chrono::Duration::seconds(limit.saturating_sub(at.elapsed()).as_secs() as i64),
        });
    }
    if let Err(error) = writer.write(&bytes).await {
        writer.abort().await;
        *upload = None;
        state.uploads.remove(&req.upload_id);
        return Err(err_to_str(backend_error_to_storage(
            error,
            entry.provider,
            &entry.bucket,
            &entry.key,
        )));
    }
    hasher.update(&bytes);
    *last = Some((*received, len, Sha256::digest(&bytes).into()));
    *received += len;
    *entry.progress.lock().expect("upload session poisoned") = (Instant::now(), true);
    Ok(ChunkResp {
        received: *received,
        expires_at: expires_in(idle),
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

pub async fn finish(state: &AppState, req: FinishReq) -> Result<FinishResp, String> {
    if let Some(sha256) = &req.sha256
        && !B64
            .decode(sha256)
            .is_ok_and(|digest| digest.len() == 32 && B64.encode(&digest) == *sha256)
    {
        return Err(err_to_str(StorageError::ConfigError {
            message: "invalid request: `sha256` must be the base64 SHA-256 of the object".into(),
        }));
    }
    let Some(entry) = state.uploads.get(&req.upload_id) else {
        return state
            .uploads
            .finished(&req.upload_id)
            .ok_or_else(|| not_found(&req.upload_id));
    };
    check_bucket(state, &req.upload_id, &entry).await?;
    let mut session = entry.session.lock().await;
    let Some(mut upload) = session.upload.take() else {
        drop(session);
        return state
            .uploads
            .finished(&req.upload_id)
            .ok_or_else(|| not_found(&req.upload_id));
    };
    if session.received < session.size {
        session.upload = Some(upload);
        return Err(err_to_str(StorageError::UploadIncomplete {
            upload_id: req.upload_id,
            received: session.received,
            size: session.size,
        }));
    }
    // From here the session ends, whatever happens.
    state.uploads.remove(&req.upload_id);
    let actual = B64.encode(session.hasher.clone().finalize());
    if let Some(expected) = req.sha256
        && expected != actual
    {
        upload.abort().await;
        return Err(err_to_str(StorageError::ChecksumMismatch {
            upload_id: req.upload_id,
            expected,
            actual,
        }));
    }
    // Send all but the commit (S3/R2: the last part), then check the bucket
    // once more right before committing: only the commit request itself
    // can race a change (local buckets check under the commit lock).
    let prepared = match upload.prepare_finish().await {
        Ok(()) => match ended_by_config(state, &req.upload_id, &entry).await {
            Some(error) => Err(error),
            None => Ok(()),
        },
        Err(error) => Err(backend_error_to_storage(
            error,
            entry.provider,
            &entry.bucket,
            &entry.key,
        )),
    };
    if let Err(error) = prepared {
        upload.abort().await;
        return Err(err_to_str(error));
    }
    match upload.finish().await {
        Ok(done) => {
            let resp = FinishResp {
                etag: done.etag,
                size: done.size,
                version_id: done.version_id,
                uri: object_uri(&entry.bucket, &entry.key),
            };
            state.uploads.remember(req.upload_id, resp.clone());
            Ok(resp)
        }
        Err(error) => {
            upload.abort().await;
            Err(err_to_str(backend_error_to_storage(
                error,
                entry.provider,
                &entry.bucket,
                &entry.key,
            )))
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

pub async fn abort(state: &AppState, req: AbortReq) -> Result<AbortResp, String> {
    let Some(entry) = state.uploads.remove(&req.upload_id) else {
        return Ok(AbortResp { aborted: false });
    };
    let upload = entry.session.lock().await.upload.take();
    match upload {
        Some(mut upload) => {
            upload.abort().await;
            Ok(AbortResp { aborted: true })
        }
        None => Ok(AbortResp { aborted: false }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::backend::mock::{MockBackend, MockCall};
    use serde_json::json;

    fn state() -> (AppState, Arc<MockBackend>) {
        limited(RelayLimits::default())
    }

    fn limited(limits: RelayLimits) -> (AppState, Arc<MockBackend>) {
        let mock = Arc::new(MockBackend::default());
        let backends = HashMap::from([("files".to_string(), mock.clone() as Arc<dyn Backend>)]);
        (AppState::new(backends).with_relay_limits(limits), mock)
    }

    async fn configure(state: &AppState, yaml: &str) {
        state.catalog.write().await.config = crate::config::WorkerConfig::from_yaml(yaml).unwrap();
    }

    fn code(error: &str) -> serde_json::Value {
        serde_json::from_str(error).unwrap()
    }

    async fn open(state: &AppState, size: u64) -> String {
        start(
            state,
            serde_json::from_value(json!({"bucket": "files", "key": "big.bin", "size": size}))
                .unwrap(),
        )
        .await
        .unwrap()
        .upload_id
    }

    async fn send(state: &AppState, id: &str, offset: u64, bytes: &[u8]) -> Result<u64, String> {
        chunk(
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
        let error = finish(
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
        let done = finish(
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
        let again = finish(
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
            !abort(&state, AbortReq { upload_id: id })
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
        let error = finish(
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
        assert!(state.uploads.is_empty());
    }

    #[tokio::test]
    async fn a_taken_key_is_refused_at_the_start_and_idle_sessions_are_aborted() {
        let (state, mock) = state();
        mock.responses.lock().unwrap().head = Some(Ok(crate::backend::HeadResp {
            metadata: None,
            checksum_sha256: None,
            checksum_type: None,
            content_type: "text/plain".into(),
            etag: "\"x\"".into(),
            last_modified: Utc::now(),
            size: 1,
        }));
        let error = start(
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
        state.uploads.abort_all().await;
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
        let error = chunk(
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
        let error = finish(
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
        let (state, _mock) = limited(RelayLimits {
            idle_empty: Duration::from_millis(150),
            idle: Duration::from_millis(600),
            ..Default::default()
        });
        let empty = open(&state, 10).await;
        let busy = open(&state, 10).await;
        send(&state, &busy, 0, b"abc").await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        // Neither an empty chunk nor a refused one keeps a session open.
        send(&state, &empty, 0, b"").await.unwrap();
        send(&state, &empty, 5, b"x").await.unwrap_err();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(state.uploads.abort_idle().await, 1, "the empty session");
        assert!(
            send(&state, &empty, 0, b"a")
                .await
                .unwrap_err()
                .contains("UPLOAD_NOT_FOUND")
        );
        send(&state, &busy, 7, b"x").await.unwrap_err();
        send(&state, &busy, 3, b"").await.unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(state.uploads.abort_idle().await, 1, "no byte for 700 ms");
    }

    #[tokio::test]
    async fn the_session_cap_says_when_a_slot_frees() {
        let (state, _mock) = limited(RelayLimits {
            max_sessions: 2,
            ..Default::default()
        });
        open(&state, 1).await;
        open(&state, 1).await;
        let error = start(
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
        let error = start(
            &state,
            serde_json::from_value(json!({"bucket": "files", "key": "c", "size": 1})).unwrap(),
        )
        .await
        .unwrap_err();
        let error = code(&error);
        assert_eq!(error["code"], "UPLOAD_BUSY");
        assert_eq!(error["budget_bytes"], 100 * MIB);
        assert_eq!(error["needed_bytes"], 40 * MIB);
        assert!(error["retry_after_seconds"].as_u64().unwrap() >= 1);
        assert!(mock.relay.lock().unwrap().aborted, "the refused one");
        assert_eq!(state.uploads.len(), 2);
        // A session that ends gives its memory back.
        abort(&state, AbortReq { upload_id: first }).await.unwrap();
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
        configure(&state, "buckets:\n  files:\n    provider: local\n").await;
        let id = open(&state, 6).await;
        send(&state, &id, 0, b"abc").await.unwrap();
        configure(
            &state,
            "buckets:\n  files:\n    provider: local\n    read_only: true\n",
        )
        .await;
        let error = send(&state, &id, 3, b"def").await.unwrap_err();
        assert_eq!(code(&error)["code"], "BUCKET_READ_ONLY");
        assert!(mock.relay.lock().unwrap().aborted);
        assert_eq!(mock.relay.lock().unwrap().bytes, b"abc");
        assert!(
            send(&state, &id, 3, b"def")
                .await
                .unwrap_err()
                .contains("UPLOAD_NOT_FOUND")
        );
    }

    #[tokio::test]
    async fn a_bucket_reconfigured_or_removed_ends_its_sessions() {
        let (state, mock) = state();
        configure(&state, "buckets:\n  files:\n    provider: local\n").await;
        let id = open(&state, 6).await;
        send(&state, &id, 0, b"abc").await.unwrap();
        // Another bucket changing leaves the session alone.
        configure(
            &state,
            "buckets:\n  files:\n    provider: local\n  other:\n    provider: local\n",
        )
        .await;
        send(&state, &id, 3, b"d").await.unwrap();
        // Its own bucket pointed at another directory ends it.
        configure(
            &state,
            "buckets:\n  files:\n    provider: local\n    bucket: elsewhere\n",
        )
        .await;
        let error = code(&send(&state, &id, 4, b"ef").await.unwrap_err());
        assert_eq!(error["code"], "UPLOAD_ABORTED");
        assert!(error["reason"].as_str().unwrap().contains("changed"));
        assert!(mock.relay.lock().unwrap().aborted);
        // ... and so does the bucket going away, at the finish too.
        let id = open(&state, 1).await;
        send(&state, &id, 0, b"x").await.unwrap();
        state.backends.write().await.clear();
        let error = finish(
            &state,
            FinishReq {
                upload_id: id,
                sha256: None,
            },
        )
        .await
        .unwrap_err();
        let error = code(&error);
        assert_eq!(error["code"], "UPLOAD_ABORTED");
        assert!(error["reason"].as_str().unwrap().contains("removed"));
    }

    #[tokio::test]
    async fn a_bucket_unavailable_for_now_keeps_its_sessions() {
        let (state, mock) = state();
        configure(&state, "buckets:\n  files:\n    provider: local\n").await;
        let id = open(&state, 6).await;
        send(&state, &id, 0, b"abc").await.unwrap();
        // Same configuration, but the bucket could not be built this time
        // (a secret that did not resolve).
        let backend = state.backends.write().await.remove("files").unwrap();
        state.catalog.write().await.errors.insert(
            "files".into(),
            crate::material::BucketError::new(
                crate::material::Stage::Secrets,
                "secret://x did not resolve",
            ),
        );
        let error = code(&send(&state, &id, 3, b"def").await.unwrap_err());
        assert_eq!(error["code"], "BUCKET_UNAVAILABLE", "{error}");
        assert!(!mock.relay.lock().unwrap().aborted, "the session stays");
        state.catalog.write().await.errors.clear();
        state.backends.write().await.insert("files".into(), backend);
        assert_eq!(send(&state, &id, 3, b"def").await.unwrap(), 6);
        finish(
            &state,
            FinishReq {
                upload_id: id,
                sha256: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(mock.relay.lock().unwrap().bytes, b"abcdef");
    }

    #[tokio::test]
    async fn a_bucket_made_read_only_while_the_last_part_goes_is_not_committed() {
        let (state, mock) = state();
        configure(&state, "buckets:\n  files:\n    provider: local\n").await;
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let id = open(&state, 3).await;
        // Each relay start resets what the mock records.
        mock.relay.lock().unwrap().hold_prepare = Some((entered.clone(), release.clone()));
        send(&state, &id, 0, b"abc").await.unwrap();
        let (finished, ()) = tokio::join!(
            finish(
                &state,
                FinishReq {
                    upload_id: id,
                    sha256: None,
                },
            ),
            async {
                entered.notified().await;
                configure(
                    &state,
                    "buckets:\n  files:\n    provider: local\n    read_only: true\n",
                )
                .await;
                release.notify_one();
            },
        );
        let error = code(&finished.unwrap_err());
        assert_eq!(error["code"], "BUCKET_READ_ONLY", "{error}");
        let relay = mock.relay.lock().unwrap();
        assert!(relay.aborted && !relay.finished);
    }
}
