//! Relay upload sessions: `storage::uploadStart`, `storage::uploadChunk`,
//! `storage::uploadFinish` and `storage::uploadAbort`.
//!
//! A client that cannot reach the provider (or the local listener) itself
//! sends an object of any size through the worker in ordered chunks of at
//! most [`CHUNK_BYTES`]. The bytes go to the provider as they arrive: a
//! pending file in a local bucket, a multipart upload on S3 and R2 (parts
//! buffered to at least 8 MiB), a resumable session on GCS. Nothing is
//! visible at the key before `uploadFinish`. A session idle for
//! [`IDLE_TIMEOUT`] is aborted and what it staged is removed.

use super::{AppState, IfNoneMatch, ensure_absent, err_to_str, validate_key};
use crate::backend::{RelayUpload, RelayUploadReq};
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
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The largest chunk `storage::uploadChunk` takes, decoded.
pub const CHUNK_BYTES: u64 = 8 * 1024 * 1024;
/// A session without a call for this long is aborted.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// The most sessions open at once (each may buffer up to two chunks).
pub const MAX_SESSIONS: usize = 32;
/// How long a finished session's answer stays, for a retried finish.
const FINISHED_KEPT: Duration = Duration::from_secs(10 * 60);
/// How often idle sessions are looked for.
const SWEEP_EVERY: Duration = Duration::from_secs(60);

/// The open relay upload sessions, by id.
#[derive(Default)]
pub struct Sessions {
    open: Mutex<HashMap<String, Arc<Entry>>>,
    finished: Mutex<HashMap<String, (FinishResp, Instant)>>,
}

struct Entry {
    bucket: String,
    key: String,
    provider: &'static str,
    touched: Mutex<Instant>,
    session: tokio::sync::Mutex<Session>,
}

struct Session {
    size: u64,
    received: u64,
    hasher: Sha256,
    /// `None` once the session is finished or aborted.
    upload: Option<Box<dyn RelayUpload>>,
}

impl Sessions {
    /// Adds the session, or hands it back when `MAX_SESSIONS` are open.
    fn insert(&self, id: String, entry: Box<Entry>) -> Result<(), Box<Entry>> {
        let mut open = self.open.lock().expect("upload sessions poisoned");
        if open.len() >= MAX_SESSIONS {
            return Err(entry);
        }
        open.insert(id, Arc::from(entry));
        Ok(())
    }

    fn len(&self) -> usize {
        self.open.lock().expect("upload sessions poisoned").len()
    }

    /// The session, marked as used now.
    fn get(&self, id: &str) -> Option<Arc<Entry>> {
        let entry = self
            .open
            .lock()
            .expect("upload sessions poisoned")
            .get(id)
            .cloned()?;
        *entry.touched.lock().expect("upload session poisoned") = Instant::now();
        Some(entry)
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

    /// Abort every session unused for `idle`; returns how many.
    pub async fn abort_idle(&self, idle: Duration) -> usize {
        let expired: Vec<Arc<Entry>> = {
            let mut open = self.open.lock().expect("upload sessions poisoned");
            let ids: Vec<String> = open
                .iter()
                .filter(|(_, entry)| {
                    entry
                        .touched
                        .lock()
                        .expect("upload session poisoned")
                        .elapsed()
                        >= idle
                })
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

    /// Abort every session (worker shutdown).
    pub async fn abort_all(&self) {
        self.abort_idle(Duration::ZERO).await;
    }

    /// Abort idle sessions every minute, for the life of the worker.
    pub fn spawn_sweeper(self: Arc<Self>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(SWEEP_EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                self.abort_idle(IDLE_TIMEOUT).await;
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
    pub upload_id: String,
    /// The largest chunk `storage::uploadChunk` takes, decoded (8 MiB).
    pub chunk_bytes: u64,
    /// When the session ends if no call uses it; each call moves it an hour
    /// ahead.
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
    if state.uploads.len() >= MAX_SESSIONS {
        return Err(err_to_str(StorageError::TooManyUploads {
            limit: MAX_SESSIONS,
        }));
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
    let upload_id = new_id();
    let entry = Box::new(Entry {
        bucket: req.bucket,
        key: req.key,
        provider: backend.provider(),
        touched: Mutex::new(Instant::now()),
        session: tokio::sync::Mutex::new(Session {
            size: req.size,
            received: 0,
            hasher: Sha256::new(),
            upload: Some(upload),
        }),
    });
    if let Err(entry) = state.uploads.insert(upload_id.clone(), entry) {
        if let Some(mut upload) = entry.session.into_inner().upload {
            upload.abort().await;
        }
        return Err(err_to_str(StorageError::TooManyUploads {
            limit: MAX_SESSIONS,
        }));
    }
    Ok(StartResp {
        upload_id,
        chunk_bytes: CHUNK_BYTES,
        expires_at: expires_at(),
    })
}

fn expires_at() -> DateTime<Utc> {
    Utc::now() + chrono::Duration::seconds(IDLE_TIMEOUT.as_secs() as i64)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
/// Append the next bytes of a relay upload.
pub struct ChunkReq {
    pub upload_id: String,
    /// Where the chunk starts: the `received` of the previous answer. A
    /// chunk sent again after a lost answer (it ends at `received`) is
    /// accepted once.
    pub offset: u64,
    /// At most `chunk_bytes` (8 MiB) once decoded.
    pub body_base64: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ChunkResp {
    /// Bytes the session holds.
    pub received: u64,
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
    let mut session = entry.session.lock().await;
    let Session {
        size,
        received,
        hasher,
        upload,
    } = &mut *session;
    let Some(writer) = upload.as_mut() else {
        return Err(not_found(&req.upload_id));
    };
    if req.offset != *received {
        if len > 0 && req.offset.checked_add(len) == Some(*received) {
            return Ok(ChunkResp {
                received: *received,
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
    *received += len;
    Ok(ChunkResp {
        received: *received,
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
    if state.read_only(&entry.bucket).await {
        upload.abort().await;
        return Err(err_to_str(StorageError::BucketReadOnly {
            bucket: entry.bucket.clone(),
        }));
    }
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
        let mock = Arc::new(MockBackend::default());
        let backends = HashMap::from([("files".to_string(), mock.clone() as Arc<dyn Backend>)]);
        (AppState::new(backends), mock)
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
        assert!(state.uploads.len() == 0);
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
        assert_eq!(state.uploads.abort_idle(Duration::from_secs(3600)).await, 0);
        assert_eq!(state.uploads.abort_idle(Duration::ZERO).await, 1);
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
}
