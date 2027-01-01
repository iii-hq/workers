//! Provider-agnostic object-storage backend.
//!
//! Every concrete provider (S3, GCS, R2, local, another worker) implements
//! `Backend`.
//! Handlers depend only on this trait — provider quirks are isolated to one
//! file each.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::ops::ControlFlow;
use thiserror::Error;

pub mod factory;
pub mod gcs;
pub mod local;
pub mod r2;
pub mod s3;
pub mod worker;

#[async_trait]
pub trait Backend: Send + Sync {
    /// Verify bucket existence/access without creating it or listing object metadata.
    async fn head_bucket(&self) -> Result<(), BackendError> {
        Err(BackendError::PresignUnsupported(
            "bucket HEAD unsupported".into(),
        ))
    }
    async fn multipart_create(
        &self,
        _req: &crate::handlers::multipart::CreateReq,
    ) -> Result<crate::handlers::multipart::CreateResp, BackendError> {
        Err(BackendError::PresignUnsupported(
            "multipart unsupported".into(),
        ))
    }
    async fn multipart_presign(
        &self,
        _req: &crate::handlers::multipart::PresignReq,
    ) -> Result<crate::handlers::multipart::PresignResp, BackendError> {
        Err(BackendError::PresignUnsupported(
            "multipart unsupported".into(),
        ))
    }
    async fn multipart_list(
        &self,
        _req: &crate::handlers::multipart::Identity,
    ) -> Result<crate::handlers::multipart::ListResp, BackendError> {
        Err(BackendError::PresignUnsupported(
            "multipart unsupported".into(),
        ))
    }
    async fn multipart_complete(
        &self,
        _req: &crate::handlers::multipart::CompleteReq,
    ) -> Result<crate::handlers::multipart::CompleteResp, BackendError> {
        Err(BackendError::PresignUnsupported(
            "multipart unsupported".into(),
        ))
    }
    async fn multipart_abort(
        &self,
        _req: &crate::handlers::multipart::Identity,
    ) -> Result<(), BackendError> {
        Err(BackendError::PresignUnsupported(
            "multipart unsupported".into(),
        ))
    }
    async fn put(&self, req: PutReq) -> Result<PutResp, BackendError>;
    async fn get(&self, req: GetReq) -> Result<GetResp, BackendError>;
    async fn head(&self, req: HeadReq) -> Result<HeadResp, BackendError>;
    async fn delete(&self, req: DeleteReq) -> Result<DeleteResp, BackendError>;
    async fn list(&self, req: ListReq) -> Result<ListResp, BackendError>;

    /// Show `visit` every object of the bucket once, in any order and a batch
    /// at a time, until it answers `Break`: with the key of the object it
    /// stopped after, or none when it took the whole batch. Then, where to go on
    /// from, which may turn out to be the end. `from`: where an earlier scan
    /// stopped. By default the pages of [`Backend::list`], each with
    /// [`SCAN_PAGE_TIMEOUT`] to come.
    async fn scan(
        &self,
        from: Option<String>,
        visit: &mut (dyn FnMut(Vec<ObjectSummary>) -> ControlFlow<Option<String>> + Send),
    ) -> Result<Option<String>, BackendError> {
        let ScanPlace {
            mut page,
            mut after,
        } = match from {
            Some(from) => ScanPlace::read(&from)?,
            None => ScanPlace::default(),
        };
        loop {
            let listed = self.list(ListReq {
                prefix: String::new(),
                delimiter: None,
                cursor: page.clone(),
                limit: SCAN_BATCH as u32,
            });
            let mut listed = tokio::time::timeout(SCAN_PAGE_TIMEOUT, listed)
                .await
                .map_err(|_| BackendError::Provider {
                    inner_code: Some("Timeout".into()),
                    message: format!(
                        "listing the bucket got no answer in {} s",
                        SCAN_PAGE_TIMEOUT.as_secs()
                    ),
                })??;
            // What an earlier scan saw of the page comes first. A page goes by key,
            // so that is known also when the last one was deleted since.
            if let Some(after) = after.take() {
                match listed.objects.iter().position(|o| o.key == after) {
                    Some(at) => drop(listed.objects.drain(..=at)),
                    None => listed.objects.retain(|object| object.key > after),
                }
            }
            let next = listed.next_cursor;
            match visit(listed.objects) {
                ControlFlow::Break(Some(key)) => {
                    let after = Some(key);
                    return Ok(Some(ScanPlace { page, after }.write()));
                }
                ControlFlow::Break(None) => {
                    return Ok(next.map(|page| {
                        ScanPlace {
                            page: Some(page),
                            after: None,
                        }
                        .write()
                    }));
                }
                ControlFlow::Continue(()) if next.is_none() => return Ok(None),
                ControlFlow::Continue(()) => page = next,
            }
        }
    }

    async fn presign(&self, req: PresignReq) -> Result<PresignResp, BackendError>;
    async fn presign_post(&self, _req: PresignPostReq) -> Result<PresignPostResp, BackendError> {
        Err(BackendError::PresignUnsupported(
            "presigned POST is not supported by this provider; use presignUrl with method PUT"
                .into(),
        ))
    }

    /// Copy `req.source_key` of `source` (another configured bucket, or this
    /// one) into `req.key` of this bucket without the bytes passing through
    /// the worker. `Ok(None)` when this pair of buckets cannot copy that way
    /// (another provider, account or endpoint); `storage::copyObject` then
    /// copies through the worker.
    async fn copy_from(
        &self,
        _source: &dyn Backend,
        _req: &CopyReq,
    ) -> Result<Option<CopyResp>, BackendError> {
        Ok(None)
    }

    /// Move `req.source_key` to `req.key` inside this bucket without the
    /// bytes passing through the worker: a copy pinned to the source's
    /// current version, then the source removed only while it is still that
    /// version. `Ok(None)` when the backend cannot; `storage::moveObject`
    /// then copies through the worker and deletes.
    async fn move_object(&self, _req: &MoveReq) -> Result<Option<MoveResp>, BackendError> {
        Ok(None)
    }

    /// Delete several keys. One outcome per key, in order: `Ok(true)`
    /// removed, `Ok(false)` already gone. The default deletes them one by
    /// one, [`DELETE_CONCURRENCY`] at a time; an `Err` fails the whole call.
    async fn delete_many(&self, keys: &[String]) -> Result<Vec<DeleteOutcome>, BackendError> {
        use futures_util::StreamExt;
        Ok(futures_util::stream::iter(keys.iter().cloned())
            .map(|key| async move {
                let result = self
                    .delete(DeleteReq {
                        key: key.clone(),
                        version_id: None,
                    })
                    .await
                    .map(|done| done.deleted);
                DeleteOutcome { key, result }
            })
            .buffered(DELETE_CONCURRENCY)
            .collect()
            .await)
    }

    /// Start a relay upload: the bytes arrive in order through
    /// [`RelayUpload::write`] and become the object at
    /// [`RelayUpload::finish`]. Unsupported by default.
    async fn begin_relay_upload(
        &self,
        _req: RelayUploadReq,
    ) -> Result<Box<dyn RelayUpload>, BackendError> {
        Err(BackendError::PresignUnsupported(
            "relay uploads are not supported by this provider".into(),
        ))
    }

    /// The largest body one `put` can carry, when the backend has a limit
    /// below what `storage::copyObject` copies through the worker.
    fn max_put_bytes(&self) -> Option<u64> {
        None
    }

    /// The concrete backend behind a `dyn Backend`, so `copy_from` can tell
    /// whether the source is one it can copy from.
    fn as_any(&self) -> &dyn std::any::Any;

    /// Provider tag used in error envelopes.
    fn provider(&self) -> &'static str;

    /// The bucket itself, whatever the configuration calls it: the provider,
    /// where it answers, and the bucket there. The same after a restart, or
    /// with another key of the account. It goes to disk (hashed), so nothing
    /// of a credential is in it.
    fn source(&self) -> String;

    /// The directory a local bucket keeps its objects in; two bucket names
    /// may share one.
    fn directory(&self) -> Option<&std::path::Path> {
        None
    }

    /// Whether a presigned GET from this backend is fetchable by a client
    /// (`storage::listBuckets` `direct_downloads`).
    fn direct_downloads(&self) -> bool {
        true
    }

    /// Reach the bucket the way `storage::testBucket` does: list at most one
    /// object at the root. Failures say which stage failed.
    async fn probe(&self) -> Result<(), ProbeFailure> {
        match self
            .list(ListReq {
                prefix: String::new(),
                delimiter: Some("/".into()),
                cursor: None,
                limit: 1,
            })
            .await
        {
            Ok(_) => Ok(()),
            Err(BackendError::NotFound) => Err(ProbeFailure::missing("the bucket does not exist")),
            Err(BackendError::AuthFailed(message)) => {
                Err(ProbeFailure::new(crate::material::Stage::Auth, message))
            }
            Err(BackendError::Unavailable(message)) => {
                Err(ProbeFailure::new(crate::material::Stage::Endpoint, message))
            }
            Err(other) => Err(ProbeFailure::new(
                crate::material::Stage::List,
                other.to_string(),
            )),
        }
    }

    /// Create the provider-side bucket when it does not exist: `Ok(true)`
    /// when this call created it, `Ok(false)` when it was already there.
    async fn ensure_bucket(&self) -> Result<bool, BackendError> {
        Err(BackendError::Provider {
            inner_code: Some("CREATE_BUCKET_UNSUPPORTED".into()),
            message: format!(
                "creating the bucket is not supported for {} buckets",
                self.provider()
            ),
        })
    }
}

/// An error and its causes, `: `-joined (SDK errors' Display alone hides
/// why), skipping a cause whose text the chain already holds.
pub fn error_chain(error: &dyn std::error::Error) -> String {
    let mut out = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let text = cause.to_string();
        if !out.contains(&text) {
            out.push_str(": ");
            out.push_str(&text);
        }
        source = cause.source();
    }
    out
}

/// Why a probe failed, as data for `storage::testBucket`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeFailure {
    pub stage: crate::material::Stage,
    pub message: String,
    /// The provider said the bucket does not exist.
    pub bucket_missing: bool,
}

impl ProbeFailure {
    pub fn new(stage: crate::material::Stage, message: impl Into<String>) -> Self {
        Self {
            stage,
            message: message.into(),
            bucket_missing: false,
        }
    }

    pub fn missing(message: impl Into<String>) -> Self {
        Self {
            stage: crate::material::Stage::Bucket,
            message: message.into(),
            bucket_missing: true,
        }
    }
}

/// A byte range of an object: `length` bytes from `offset`, or to the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub offset: u64,
    pub length: Option<u64>,
}

impl ByteRange {
    /// The `[start, end)` span this range covers in an object of `size`
    /// bytes, clamped to the end. An offset past the end is
    /// `InvalidRange`; an offset equal to the size is an empty span.
    pub fn span(&self, size: u64) -> Result<(u64, u64), BackendError> {
        if self.offset > size {
            return Err(BackendError::InvalidRange {
                offset: self.offset,
                size,
            });
        }
        let end = match self.length {
            Some(length) => self.offset.saturating_add(length).min(size),
            None => size,
        };
        Ok((self.offset, end))
    }

    /// `ObjectTooLarge` when the span is longer than `cap`.
    pub fn check_cap(start: u64, end: u64, cap: Option<u64>) -> Result<(), BackendError> {
        match cap {
            Some(cap) if end - start > cap => Err(BackendError::ObjectTooLarge {
                actual_size: end - start,
                cap,
            }),
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PutReq {
    pub key: String,
    pub body: Vec<u8>,
    pub content_type: String,
    pub cache_control: Option<String>,
    pub metadata: HashMap<String, String>,
    /// Write only when the key holds no object, atomically:
    /// `BackendError::AlreadyExists` otherwise.
    pub if_none_match: bool,
}

#[derive(Debug, Clone)]
pub struct PutResp {
    pub etag: String,
    pub size: u64,
    pub version_id: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct GetReq {
    pub key: String,
    pub version_id: Option<String>,
    /// If set, the backend MUST return `BackendError::ObjectTooLarge` (with the
    /// real size) instead of buffering an object whose advertised content_length
    /// exceeds this cap. Prevents memory amplification when callers only accept
    /// inline-sized objects. With `range`, the cap applies to the bytes
    /// returned, not to the object.
    pub max_inline_bytes: Option<u64>,
    /// Read only these bytes. `None` reads the whole object.
    pub range: Option<ByteRange>,
}

#[derive(Debug, Clone)]
pub struct GetResp {
    /// The bytes read: the whole object, or the requested range.
    pub body: Vec<u8>,
    pub content_type: String,
    pub etag: String,
    pub last_modified: DateTime<Utc>,
    /// The object's total size.
    pub size: u64,
    /// Where `body` starts in the object (0 for a whole read).
    pub offset: u64,
    /// The object's own headers, when the provider answers them with the
    /// bytes. `None`: ask for them with [`Backend::head`].
    pub headers: Option<ObjectHeaders>,
}

/// What a copy keeps of an object besides its bytes and content type.
#[derive(Debug, Clone, Default)]
pub struct ObjectHeaders {
    pub cache_control: Option<String>,
    pub metadata: HashMap<String, String>,
}

/// A copy into this bucket (`Backend::copy_from`). A `None` field keeps the
/// source object's value; setting any of them replaces the destination's
/// content type, cache control and metadata together (S3's `REPLACE`), the
/// unset content type and metadata taken from the source.
#[derive(Debug, Clone, Default)]
pub struct CopyReq {
    pub source_key: String,
    pub key: String,
    pub content_type: Option<String>,
    pub cache_control: Option<String>,
    pub metadata: Option<HashMap<String, String>>,
    /// Copy only when the destination key holds no object, atomically:
    /// `BackendError::AlreadyExists` otherwise.
    pub if_none_match: bool,
}

impl CopyReq {
    /// Whether the destination keeps the source's headers as they are.
    pub fn keeps_headers(&self) -> bool {
        self.content_type.is_none() && self.cache_control.is_none() && self.metadata.is_none()
    }
}

#[derive(Debug, Clone)]
pub struct CopyResp {
    pub etag: String,
    pub size: u64,
    pub version_id: Option<String>,
}

/// A move inside one bucket (`Backend::move_object`).
#[derive(Debug, Clone, Default)]
pub struct MoveReq {
    pub source_key: String,
    pub key: String,
    /// Move only when the destination key holds no object, atomically.
    pub if_none_match: bool,
}

#[derive(Debug)]
pub struct MoveResp {
    pub etag: String,
    pub size: u64,
    pub version_id: Option<String>,
    /// What became of the source once the copy was made.
    pub source: SourceRemoval,
}

/// The removal of a moved object's source, after the copy succeeded.
#[derive(Debug)]
pub struct SourceRemoval {
    /// The source is gone (removed, or already absent).
    pub deleted: bool,
    /// How the removal was kept from deleting a newer source.
    pub check: SourceCheck,
    /// Why the source is still there, when `deleted` is false.
    pub kept: Option<SourceKept>,
}

impl SourceRemoval {
    pub fn deleted(check: SourceCheck) -> Self {
        Self {
            deleted: true,
            check,
            kept: None,
        }
    }

    pub fn changed(check: SourceCheck) -> Self {
        Self {
            deleted: false,
            check,
            kept: Some(SourceKept::Changed),
        }
    }

    pub fn failed(check: SourceCheck, error: BackendError) -> Self {
        Self {
            deleted: false,
            check,
            kept: Some(SourceKept::Failed(error)),
        }
    }
}

/// How a move made sure it only removed the version it copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceCheck {
    /// Atomically: under the local store's lock, or a delete the provider
    /// refuses when the object is no longer that version (S3 `If-Match`,
    /// GCS `ifGenerationMatch`).
    Conditional,
    /// A HEAD compared just before an unconditional delete: a write landing
    /// between the two is deleted too (on a versioned bucket it stays as a
    /// noncurrent version). Used where the provider ignores `If-Match` on
    /// DeleteObject (MinIO).
    Head,
}

impl SourceCheck {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Conditional => "conditional",
            Self::Head => "head",
        }
    }
}

/// Why a moved object's source was left in place.
#[derive(Debug)]
pub enum SourceKept {
    /// It was replaced after the copy: the destination holds the version
    /// that was copied, the source the newer one.
    Changed,
    /// Its delete failed.
    Failed(BackendError),
}

/// About how many objects `Backend::scan` shows at a time.
pub const SCAN_BATCH: usize = 1_000;

/// Where a scan of listed pages goes on: a page, by the provider's own cursor,
/// and the last key of it that was seen.
#[derive(Debug, Default, PartialEq)]
struct ScanPlace {
    page: Option<String>,
    after: Option<String>,
}

impl ScanPlace {
    fn write(&self) -> String {
        serde_json::json!([self.page, self.after]).to_string()
    }

    fn read(cursor: &str) -> Result<Self, BackendError> {
        let (page, after) = serde_json::from_str(cursor).map_err(|_| BackendError::Provider {
            inner_code: Some("InvalidCursor".into()),
            message: "the cursor is not one that a scan of this bucket answered".into(),
        })?;
        Ok(Self { page, after })
    }
}

/// How long one page of the listing may take in `Backend::scan`.
pub const SCAN_PAGE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// How many deletes `Backend::delete_many` runs at once by default.
pub const DELETE_CONCURRENCY: usize = 8;

/// One key's result in `Backend::delete_many`.
#[derive(Debug)]
pub struct DeleteOutcome {
    pub key: String,
    /// `Ok(true)` removed, `Ok(false)` already gone.
    pub result: Result<bool, BackendError>,
}

/// Keys under this prefix are the worker's own (the S3 delete probe):
/// clients can neither read nor write them, and listings and object events
/// leave them out.
pub const RESERVED_PREFIX: &str = ".iii-storage/";

/// Whether `key` is under [`RESERVED_PREFIX`].
pub fn is_reserved_key(key: &str) -> bool {
    key.starts_with(RESERVED_PREFIX)
}

/// A copy's source was replaced while it was being copied: nothing was
/// written; the caller may retry.
pub fn source_changed() -> BackendError {
    BackendError::SourceChanged
}

/// The largest write a relay upload takes at once (`storage::uploadChunk`'s
/// chunk).
pub const RELAY_WRITE_MAX: u64 = 8 * 1024 * 1024;

/// A relay upload to start (`Backend::begin_relay_upload`).
#[derive(Debug, Clone)]
pub struct RelayUploadReq {
    pub key: String,
    pub content_type: String,
    /// The object's size, declared up front: every byte arrives before
    /// `finish`.
    pub size: u64,
    /// Commit only when the key holds no object, atomically.
    pub if_none_match: bool,
}

/// A relay upload in progress: the bytes go to the provider as they come
/// (in parts, a resumable session, or a pending file), and nothing is
/// visible at the key before `finish`.
#[async_trait]
pub trait RelayUpload: Send {
    /// The most memory the upload holds at once (the bytes it buffers
    /// before sending them on), for the worker's relay memory budget.
    fn buffer_bytes(&self) -> u64;
    /// Append the next bytes, at most [`RELAY_WRITE_MAX`] at a time. A
    /// failure leaves the upload unusable: the caller aborts it.
    async fn write(&mut self, bytes: &[u8]) -> Result<(), BackendError>;

    /// Send everything [`RelayUpload::finish`] can send before the request
    /// that commits the object (S3/R2: the last part; GCS: all but under
    /// 256 KiB), so the caller can check the bucket right before the
    /// commit. Nothing to send by default.
    async fn prepare_finish(&mut self) -> Result<(), BackendError> {
        Ok(())
    }
    /// Make everything written the object at the key.
    async fn finish(&mut self) -> Result<PutResp, BackendError>;
    /// Give the upload up and remove what the provider staged for it. After
    /// a failure (or a call dropped before its answer) it can be called
    /// again; once it is done, it does nothing.
    async fn abort(&mut self) -> Result<(), BackendError>;
}

/// Add `bytes` to a relay upload's buffer, which holds at most one `piece`:
/// allocated once at the size it will reach (`left` bytes of the object are
/// still to be sent, these included), never grown by doubling.
fn fill_piece(buffer: &mut Vec<u8>, bytes: &[u8], piece: usize, left: u64) {
    if buffer.capacity() < buffer.len() + bytes.len() {
        let whole = left.min(piece as u64) as usize;
        buffer.reserve_exact(whole.max(buffer.len() + bytes.len()) - buffer.len());
    }
    buffer.extend_from_slice(bytes);
}

/// A [`Backend::source`]. A URL may hold a password, so of the endpoint only
/// where it leads is told.
fn source_name(provider: &str, endpoint: Option<&str>, rest: &[&str]) -> String {
    let endpoint = endpoint
        .and_then(|endpoint| url::Url::parse(endpoint).ok())
        .map(|url| format!("{}{}", url.origin().ascii_serialization(), url.path()))
        .unwrap_or_default();
    let mut name = format!("{provider}\n{endpoint}");
    for part in rest {
        name.push('\n');
        name.push_str(part);
    }
    name
}

#[derive(Debug, Clone, Default)]
pub struct HeadReq {
    pub key: String,
    pub version_id: Option<String>,
    pub checksum_mode: bool,
}

#[derive(Debug, Clone)]
pub struct HeadResp {
    pub metadata: Option<HashMap<String, String>>,
    pub checksum_sha256: Option<String>,
    pub checksum_type: Option<String>,
    pub content_type: String,
    pub cache_control: Option<String>,
    pub etag: String,
    pub last_modified: DateTime<Utc>,
    pub size: u64,
    /// Its bytes may take a right this HEAD did not ask for: the one on the
    /// key of a key service they are encrypted with. So it is when nobody
    /// says how they are.
    pub may_need_key: bool,
}

#[derive(Debug, Clone)]
pub struct DeleteReq {
    pub key: String,
    pub version_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DeleteResp {
    pub deleted: bool,
}

#[derive(Debug, Clone)]
pub struct ListReq {
    pub prefix: String,
    pub delimiter: Option<String>,
    pub cursor: Option<String>,
    pub limit: u32,
}

#[derive(Debug, Clone)]
pub struct ObjectSummary {
    pub key: String,
    pub etag: String,
    pub size: u64,
    pub last_modified: DateTime<Utc>,
    pub content_type: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ListResp {
    pub objects: Vec<ObjectSummary>,
    pub common_prefixes: Vec<String>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresignMethod {
    Get,
    Put,
}

#[derive(Debug, Clone)]
pub struct PresignReq {
    pub key: String,
    pub method: PresignMethod,
    pub content_type: Option<String>,
    /// PUT only: the upload succeeds only when the key holds no object.
    /// The answer's `headers` say what the client must send.
    pub if_none_match: bool,
    pub expires_in_seconds: u64,
    /// GET-only: override the `Content-Disposition` header on the served response.
    /// Ignored for `Put` presign; providers SHOULD return an error if set on a Put.
    pub response_content_disposition: Option<String>,
    /// GET-only: override the `Content-Type` header on the served response.
    /// Ignored for `Put` presign; providers SHOULD return an error if set on a Put.
    pub response_content_type: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PresignResp {
    pub url: String,
    pub expires_at: DateTime<Utc>,
    /// Headers the request must carry as they are (signed into the URL).
    pub headers: HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct PresignPostReq {
    pub key: String,
    pub content_type: String,
    pub expires_in_seconds: u64,
    pub max_size_bytes: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct PresignPostResp {
    pub url: String,
    pub fields: HashMap<String, String>,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Error)]
pub enum BackendError {
    #[error("object not found")]
    NotFound,

    #[error("authentication failed: {0}")]
    AuthFailed(String),

    #[error("presign unsupported: {0}")]
    PresignUnsupported(String),

    /// The remote object exists but its size exceeds `max_inline_bytes`. Backends
    /// signal this BEFORE buffering the body, so callers can reject without
    /// holding the bytes in memory.
    #[error("object too large: {actual_size} > {cap}")]
    ObjectTooLarge { actual_size: u64, cap: u64 },

    /// A ranged read whose offset is past the end of the object.
    #[error("offset {offset} past the end of a {size}-byte object")]
    InvalidRange { offset: u64, size: u64 },

    /// A write that must not replace an object found the key taken.
    #[error("the key already holds an object")]
    AlreadyExists,

    /// A write to a bucket configured `read_only`.
    #[error("the bucket is read-only")]
    ReadOnly,

    /// A copy's source was replaced while it was being copied; nothing was
    /// written.
    #[error("the source object changed during the copy; retry")]
    SourceChanged,
    /// What serves the bucket cannot be reached at all: no worker serves a
    /// worker bucket's function. Answered as `BUCKET_UNAVAILABLE`.
    #[error("bucket unavailable: {0}")]
    Unavailable(String),

    /// Wraps any other provider-side error. `inner_code` is the SDK's stable
    /// code (e.g. AWS error code, GCS HTTP status, CF API error number).
    #[error("provider error: {message}")]
    Provider {
        inner_code: Option<String>,
        message: String,
    },
}

/// A provider's HTTP side for tests: records every request and answers what
/// the test says.
#[cfg(test)]
pub mod fake {
    use axum::http::HeaderMap;
    use axum::response::Response;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Clone)]
    pub struct Seen {
        pub method: String,
        pub path: String,
        pub query: HashMap<String, String>,
        pub headers: HeaderMap,
        pub body: Vec<u8>,
    }

    pub struct FakeProvider {
        pub url: String,
        seen: Arc<Mutex<Vec<Seen>>>,
        server: tokio::task::JoinHandle<()>,
    }

    impl FakeProvider {
        /// `answer` gets the requests before this one and this one.
        pub async fn start(
            answer: impl Fn(&[Seen], &Seen) -> Response + Send + Sync + 'static,
        ) -> Self {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
            let log = seen.clone();
            let answer = Arc::new(answer);
            let app = axum::Router::new().fallback(move |request: axum::extract::Request| {
                let (log, answer) = (log.clone(), answer.clone());
                async move {
                    let (parts, body) = request.into_parts();
                    let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
                    let query = parts.uri.query().unwrap_or("");
                    let now = Seen {
                        method: parts.method.to_string(),
                        path: parts.uri.path().to_string(),
                        query: url::form_urlencoded::parse(query.as_bytes())
                            .into_owned()
                            .collect(),
                        headers: parts.headers,
                        body: body.to_vec(),
                    };
                    let mut log = log.lock().unwrap();
                    let response = answer(&log, &now);
                    log.push(now);
                    response
                }
            });
            let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            Self { url, seen, server }
        }

        pub fn seen(&self) -> Vec<Seen> {
            self.seen.lock().unwrap().clone()
        }
    }

    impl Drop for FakeProvider {
        fn drop(&mut self) {
            self.server.abort();
        }
    }

    pub fn reply(status: u16, headers: &[(&str, &str)], body: impl Into<String>) -> Response {
        let mut response = Response::builder().status(status);
        for (name, value) in headers {
            response = response.header(*name, *value);
        }
        response.body(body.into().into()).unwrap()
    }
}

#[cfg(test)]
pub mod mock {
    use super::*;
    use std::sync::Mutex;

    /// Where a test stops a call: the call says it got there and waits to be
    /// released.
    #[derive(Clone, Default)]
    pub struct Hold {
        reached: std::sync::Arc<tokio::sync::Notify>,
        released: std::sync::Arc<tokio::sync::Notify>,
    }

    impl Hold {
        pub async fn reached(&self) {
            self.reached.notified().await;
        }

        pub fn release(&self) {
            self.released.notify_one();
        }

        async fn pass(hold: Option<Self>) {
            if let Some(hold) = hold {
                hold.reached.notify_one();
                hold.released.notified().await;
            }
        }
    }

    /// A `Backend` that records calls and serves canned responses. Use in
    /// handler tests so the handler logic is exercised without any real
    /// network or process.
    #[derive(Default)]
    pub struct MockBackend {
        pub calls: Mutex<Vec<MockCall>>,
        pub responses: Mutex<MockResponses>,
        /// What the last relay upload received and how it ended.
        pub relay: std::sync::Arc<Mutex<MockRelay>>,
        /// The `buffer_bytes` relay uploads report.
        pub relay_buffer: std::sync::atomic::AtomicU64,
        /// Stops `begin_relay_upload` once the upload exists.
        pub hold_start: Mutex<Option<Hold>>,
    }

    #[derive(Default)]
    pub struct MockRelay {
        pub bytes: Vec<u8>,
        pub finished: bool,
        pub aborted: bool,
        /// How many times `prepare_finish` ran.
        pub prepared: usize,
        pub hold_write: Option<Hold>,
        pub hold_prepare: Option<Hold>,
        pub hold_finish: Option<Hold>,
        pub hold_abort: Option<Hold>,
        /// How many aborts the provider refuses first.
        pub refuse_aborts: usize,
    }

    struct MockRelayUpload(std::sync::Arc<Mutex<MockRelay>>, u64);

    #[async_trait]
    impl RelayUpload for MockRelayUpload {
        fn buffer_bytes(&self) -> u64 {
            self.1
        }

        async fn write(&mut self, bytes: &[u8]) -> Result<(), BackendError> {
            let hold = self.0.lock().unwrap().hold_write.clone();
            Hold::pass(hold).await;
            self.0.lock().unwrap().bytes.extend_from_slice(bytes);
            Ok(())
        }

        async fn prepare_finish(&mut self) -> Result<(), BackendError> {
            let hold = {
                let mut relay = self.0.lock().unwrap();
                relay.prepared += 1;
                relay.hold_prepare.clone()
            };
            Hold::pass(hold).await;
            Ok(())
        }

        async fn finish(&mut self) -> Result<PutResp, BackendError> {
            let hold = self.0.lock().unwrap().hold_finish.clone();
            Hold::pass(hold).await;
            let mut relay = self.0.lock().unwrap();
            relay.finished = true;
            Ok(PutResp {
                etag: "\"relayed\"".to_string(),
                size: relay.bytes.len() as u64,
                version_id: None,
            })
        }

        async fn abort(&mut self) -> Result<(), BackendError> {
            let hold = self.0.lock().unwrap().hold_abort.clone();
            Hold::pass(hold).await;
            let mut state = self.0.lock().unwrap();
            if state.refuse_aborts > 0 {
                state.refuse_aborts -= 1;
                return Err(BackendError::AuthFailed("no abort for now".into()));
            }
            state.aborted = true;
            Ok(())
        }
    }

    #[derive(Debug, Clone)]
    pub enum MockCall {
        Put(PutReq),
        Get(GetReq),
        Head(HeadReq),
        Delete(DeleteReq),
        List(ListReq),
        Presign(PresignReq),
        PresignPost(PresignPostReq),
        RelayStart(RelayUploadReq),
    }

    #[derive(Default)]
    pub struct MockResponses {
        pub put: Option<Result<PutResp, BackendError>>,
        pub get: Option<Result<GetResp, BackendError>>,
        pub head: Option<Result<HeadResp, BackendError>>,
        pub delete: Option<Result<DeleteResp, BackendError>>,
        pub list: Option<Result<ListResp, BackendError>>,
        pub presign: Option<Result<PresignResp, BackendError>>,
        pub presign_post: Option<Result<PresignPostResp, BackendError>>,
        /// A whole-call failure of `delete_many` (S3's DeleteObjects).
        pub delete_many: Option<BackendError>,
    }

    #[async_trait]
    impl Backend for MockBackend {
        async fn put(&self, req: PutReq) -> Result<PutResp, BackendError> {
            self.calls.lock().unwrap().push(MockCall::Put(req));
            self.responses
                .lock()
                .unwrap()
                .put
                .clone()
                .unwrap_or_else(|| {
                    Ok(PutResp {
                        etag: "\"deadbeef\"".to_string(),
                        size: 0,
                        version_id: None,
                    })
                })
        }

        async fn get(&self, req: GetReq) -> Result<GetResp, BackendError> {
            // Mirror real backends: reject oversized reads BEFORE returning
            // the body so handler tests exercise the same cap path as production.
            let cap = req.max_inline_bytes;
            let range = req.range;
            self.calls.lock().unwrap().push(MockCall::Get(req));
            let mut resp = self
                .responses
                .lock()
                .unwrap()
                .get
                .clone()
                .unwrap_or_else(|| Err(BackendError::NotFound))?;
            let (start, end) = match range {
                Some(range) => range.span(resp.size)?,
                None => (0, resp.size),
            };
            ByteRange::check_cap(start, end, cap)?;
            if range.is_some() {
                let body_end = (end as usize).min(resp.body.len());
                resp.body = resp.body[(start as usize).min(body_end)..body_end].to_vec();
                resp.offset = start;
            }
            Ok(resp)
        }

        async fn head(&self, req: HeadReq) -> Result<HeadResp, BackendError> {
            self.calls.lock().unwrap().push(MockCall::Head(req));
            self.responses
                .lock()
                .unwrap()
                .head
                .clone()
                .unwrap_or(Err(BackendError::NotFound))
        }

        async fn delete_many(&self, keys: &[String]) -> Result<Vec<DeleteOutcome>, BackendError> {
            if let Some(error) = self.responses.lock().unwrap().delete_many.clone() {
                return Err(error);
            }
            let mut outcomes = Vec::new();
            for key in keys {
                let result = self
                    .delete(DeleteReq {
                        key: key.clone(),
                        version_id: None,
                    })
                    .await
                    .map(|done| done.deleted);
                outcomes.push(DeleteOutcome {
                    key: key.clone(),
                    result,
                });
            }
            Ok(outcomes)
        }

        async fn delete(&self, req: DeleteReq) -> Result<DeleteResp, BackendError> {
            self.calls.lock().unwrap().push(MockCall::Delete(req));
            self.responses
                .lock()
                .unwrap()
                .delete
                .clone()
                .unwrap_or(Ok(DeleteResp { deleted: true }))
        }

        async fn list(&self, req: ListReq) -> Result<ListResp, BackendError> {
            self.calls.lock().unwrap().push(MockCall::List(req));
            self.responses
                .lock()
                .unwrap()
                .list
                .clone()
                .unwrap_or_else(|| {
                    Ok(ListResp {
                        objects: Vec::new(),
                        common_prefixes: Vec::new(),
                        next_cursor: None,
                    })
                })
        }

        async fn presign(&self, req: PresignReq) -> Result<PresignResp, BackendError> {
            let expires_in = req.expires_in_seconds;
            self.calls.lock().unwrap().push(MockCall::Presign(req));
            self.responses
                .lock()
                .unwrap()
                .presign
                .clone()
                .unwrap_or_else(|| {
                    Ok(PresignResp {
                        url: "https://example.test/presigned".to_string(),
                        expires_at: Utc::now() + chrono::Duration::seconds(expires_in as i64),
                        headers: HashMap::new(),
                    })
                })
        }

        async fn presign_post(&self, req: PresignPostReq) -> Result<PresignPostResp, BackendError> {
            let expires_in = req.expires_in_seconds;
            let key = req.key.clone();
            let content_type = req.content_type.clone();
            self.calls.lock().unwrap().push(MockCall::PresignPost(req));
            self.responses
                .lock()
                .unwrap()
                .presign_post
                .clone()
                .unwrap_or_else(|| {
                    Ok(PresignPostResp {
                        url: "https://example.test/presigned-post".to_string(),
                        fields: HashMap::from([
                            ("key".to_string(), key),
                            ("Content-Type".to_string(), content_type),
                        ]),
                        expires_at: Utc::now() + chrono::Duration::seconds(expires_in as i64),
                    })
                })
        }

        async fn begin_relay_upload(
            &self,
            req: RelayUploadReq,
        ) -> Result<Box<dyn RelayUpload>, BackendError> {
            self.calls.lock().unwrap().push(MockCall::RelayStart(req));
            *self.relay.lock().unwrap() = MockRelay::default();
            let hold = self.hold_start.lock().unwrap().clone();
            Hold::pass(hold).await;
            Ok(Box::new(MockRelayUpload(
                self.relay.clone(),
                self.relay_buffer.load(std::sync::atomic::Ordering::SeqCst),
            )))
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn provider(&self) -> &'static str {
            "mock"
        }

        fn source(&self) -> String {
            "mock".into()
        }
    }

    /// A bucket in memory that really holds what is written, listed by key in
    /// pages as the providers do.
    #[derive(Default)]
    pub struct MemoryBackend {
        objects: Mutex<std::collections::BTreeMap<String, (ObjectSummary, Vec<u8>)>>,
        /// Stops every listing, once it has its page and before it answers.
        pub hold_list: Mutex<Option<Hold>>,
        /// What a listing answers instead.
        pub fail_list: Mutex<Option<BackendError>>,
        /// How long each listing takes.
        pub list_takes: Mutex<std::time::Duration>,
        /// Stops every write, once the object is there and before it answers.
        pub hold_put: Mutex<Option<Hold>>,
        /// Stops every read before it looks at the object.
        pub hold_get: Mutex<Option<Hold>>,
        /// How long each read takes.
        pub get_takes: Mutex<std::time::Duration>,
        /// What asking for one object's size answers instead.
        pub fail_head: Mutex<Option<BackendError>>,
        /// What a read answers instead.
        pub fail_get: Mutex<Option<BackendError>>,
        /// Whether its objects are encrypted with a key of a key service.
        pub may_need_key: std::sync::atomic::AtomicBool,
        /// Which bucket it is ([`Backend::source`]).
        pub source: Mutex<String>,
        /// How many reads there were.
        pub gets: std::sync::atomic::AtomicUsize,
        /// How many times the first page was asked for.
        pub readings: std::sync::atomic::AtomicUsize,
        /// How many pages were asked for.
        pub pages: std::sync::atomic::AtomicUsize,
        writes: std::sync::atomic::AtomicU64,
    }

    impl MemoryBackend {
        /// Hold these, as `(key, seconds after an instant)`.
        pub fn with(files: impl IntoIterator<Item = (String, i64)>) -> std::sync::Arc<Self> {
            let backend = Self::default();
            for (key, second) in files {
                backend.add(&key, second);
            }
            std::sync::Arc::new(backend)
        }

        pub fn at(second: i64) -> DateTime<Utc> {
            DateTime::from_timestamp(1_700_000_000 + second, 0).unwrap()
        }

        /// An object somebody else wrote.
        pub fn add(&self, key: &str, second: i64) {
            self.store(key, b"x".to_vec(), Self::at(second));
        }

        /// An object with these bytes, written now.
        pub fn add_bytes(&self, key: &str, body: Vec<u8>) {
            self.store(key, body, Utc::now());
        }

        /// An object with these bytes, written then.
        pub fn add_bytes_at(&self, key: &str, body: Vec<u8>, second: i64) {
            self.store(key, body, Self::at(second));
        }

        /// The listing tells its content type.
        pub fn set_type(&self, key: &str, content_type: &str) {
            let mut objects = self.objects.lock().unwrap();
            objects.get_mut(key).unwrap().0.content_type = Some(content_type.into());
        }

        /// Somebody else deletes it.
        pub fn take(&self, key: &str) {
            self.objects.lock().unwrap().remove(key);
        }

        pub fn readings(&self) -> usize {
            self.readings.load(std::sync::atomic::Ordering::SeqCst)
        }

        pub fn gets(&self) -> usize {
            self.gets.load(std::sync::atomic::Ordering::SeqCst)
        }

        fn store(&self, key: &str, body: Vec<u8>, at: DateTime<Utc>) -> PutResp {
            let write = self
                .writes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let summary = ObjectSummary {
                key: key.to_string(),
                etag: format!("\"{write:032x}\""),
                size: body.len() as u64,
                last_modified: at,
                content_type: None,
            };
            let done = PutResp {
                etag: summary.etag.clone(),
                size: summary.size,
                version_id: None,
            };
            self.objects
                .lock()
                .unwrap()
                .insert(key.to_string(), (summary, body));
            done
        }

        fn body(&self, key: &str) -> Result<(ObjectSummary, Vec<u8>), BackendError> {
            let objects = self.objects.lock().unwrap();
            objects.get(key).cloned().ok_or(BackendError::NotFound)
        }
    }

    struct MemoryUpload {
        backend: std::sync::Arc<MemoryBackend>,
        key: String,
        bytes: Vec<u8>,
    }

    #[async_trait]
    impl RelayUpload for MemoryUpload {
        fn buffer_bytes(&self) -> u64 {
            0
        }

        async fn write(&mut self, bytes: &[u8]) -> Result<(), BackendError> {
            self.bytes.extend_from_slice(bytes);
            Ok(())
        }

        async fn finish(&mut self) -> Result<PutResp, BackendError> {
            let bytes = std::mem::take(&mut self.bytes);
            Ok(self.backend.store(&self.key, bytes, Utc::now()))
        }

        async fn abort(&mut self) -> Result<(), BackendError> {
            Ok(())
        }
    }

    /// The client of a [`MemoryBackend`], which the test keeps.
    pub struct Memory(pub std::sync::Arc<MemoryBackend>);

    #[async_trait]
    impl Backend for Memory {
        async fn put(&self, req: PutReq) -> Result<PutResp, BackendError> {
            let done = self.0.store(&req.key, req.body, Utc::now());
            let hold = self.0.hold_put.lock().unwrap().clone();
            Hold::pass(hold).await;
            Ok(done)
        }

        async fn get(&self, req: GetReq) -> Result<GetResp, BackendError> {
            self.0
                .gets
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            assert_ne!(req.key, "panic.jpg", "a client that breaks");
            let takes = *self.0.get_takes.lock().unwrap();
            tokio::time::sleep(takes).await;
            let hold = self.0.hold_get.lock().unwrap().clone();
            Hold::pass(hold).await;
            if let Some(error) = self.0.fail_get.lock().unwrap().clone() {
                return Err(error);
            }
            let (summary, body) = self.0.body(&req.key)?;
            let (start, end) = match req.range {
                Some(range) => range.span(summary.size)?,
                None => (0, summary.size),
            };
            ByteRange::check_cap(start, end, req.max_inline_bytes)?;
            Ok(GetResp {
                body: body[start as usize..end as usize].to_vec(),
                content_type: "application/octet-stream".into(),
                etag: summary.etag,
                last_modified: summary.last_modified,
                size: summary.size,
                offset: start,
                headers: None,
            })
        }

        async fn head(&self, req: HeadReq) -> Result<HeadResp, BackendError> {
            if let Some(error) = self.0.fail_head.lock().unwrap().clone() {
                return Err(error);
            }
            let (summary, _) = self.0.body(&req.key)?;
            Ok(HeadResp {
                metadata: None,
                checksum_sha256: None,
                checksum_type: None,
                content_type: "application/octet-stream".into(),
                cache_control: None,
                etag: summary.etag,
                last_modified: summary.last_modified,
                size: summary.size,
                may_need_key: self
                    .0
                    .may_need_key
                    .load(std::sync::atomic::Ordering::SeqCst),
            })
        }

        async fn delete(&self, req: DeleteReq) -> Result<DeleteResp, BackendError> {
            let gone = self.0.objects.lock().unwrap().remove(&req.key);
            Ok(DeleteResp {
                deleted: gone.is_some(),
            })
        }

        async fn list(&self, req: ListReq) -> Result<ListResp, BackendError> {
            use std::sync::atomic::Ordering::SeqCst;
            self.0.pages.fetch_add(1, SeqCst);
            if req.cursor.is_none() {
                self.0.readings.fetch_add(1, SeqCst);
            }
            let page: Vec<ObjectSummary> = {
                let objects = self.0.objects.lock().unwrap();
                let after = req.cursor.clone().unwrap_or_default();
                let page = objects.range::<String, _>((
                    std::ops::Bound::Excluded(after),
                    std::ops::Bound::Unbounded,
                ));
                page.map(|(_, (summary, _))| summary.clone())
                    .take(req.limit as usize + 1)
                    .collect()
            };
            let takes = *self.0.list_takes.lock().unwrap();
            tokio::time::sleep(takes).await;
            let hold = self.0.hold_list.lock().unwrap().clone();
            Hold::pass(hold).await;
            if let Some(error) = self.0.fail_list.lock().unwrap().clone() {
                return Err(error);
            }
            let more = page.len() > req.limit as usize;
            let objects: Vec<_> = page.into_iter().take(req.limit as usize).collect();
            Ok(ListResp {
                next_cursor: more.then(|| objects.last().unwrap().key.clone()),
                objects,
                common_prefixes: Vec::new(),
            })
        }

        async fn presign(&self, _req: PresignReq) -> Result<PresignResp, BackendError> {
            Err(BackendError::PresignUnsupported("in memory".into()))
        }

        async fn copy_from(
            &self,
            source: &dyn Backend,
            req: &CopyReq,
        ) -> Result<Option<CopyResp>, BackendError> {
            let Some(source) = source.as_any().downcast_ref::<Memory>() else {
                return Ok(None);
            };
            let (_, body) = source.0.body(&req.source_key)?;
            let done = self.0.store(&req.key, body, Utc::now());
            Ok(Some(CopyResp {
                etag: done.etag,
                size: done.size,
                version_id: None,
            }))
        }

        async fn move_object(&self, req: &MoveReq) -> Result<Option<MoveResp>, BackendError> {
            let (_, body) = self.0.body(&req.source_key)?;
            let done = self.0.store(&req.key, body, Utc::now());
            self.0.take(&req.source_key);
            Ok(Some(MoveResp {
                etag: done.etag,
                size: done.size,
                version_id: None,
                source: SourceRemoval::deleted(SourceCheck::Conditional),
            }))
        }

        async fn begin_relay_upload(
            &self,
            req: RelayUploadReq,
        ) -> Result<Box<dyn RelayUpload>, BackendError> {
            Ok(Box::new(MemoryUpload {
                backend: self.0.clone(),
                key: req.key,
                bytes: Vec::new(),
            }))
        }

        /// Its parts held nine bytes, whatever the call says.
        async fn multipart_complete(
            &self,
            req: &crate::handlers::multipart::CompleteReq,
        ) -> Result<crate::handlers::multipart::CompleteResp, BackendError> {
            let done = self.0.store(&req.key, vec![0; 9], Utc::now());
            Ok(crate::handlers::multipart::CompleteResp {
                etag: done.etag,
                checksum_sha256: None,
                checksum_type: None,
            })
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn provider(&self) -> &'static str {
            "memory"
        }

        fn source(&self) -> String {
            self.0.source.lock().unwrap().clone()
        }
    }

    // BackendError doesn't derive Clone (thiserror doesn't), so we add a manual
    // one strictly for the mock — production code never clones it.
    impl Clone for BackendError {
        fn clone(&self) -> Self {
            match self {
                BackendError::NotFound => BackendError::NotFound,
                BackendError::AuthFailed(s) => BackendError::AuthFailed(s.clone()),
                BackendError::PresignUnsupported(s) => BackendError::PresignUnsupported(s.clone()),
                BackendError::ObjectTooLarge { actual_size, cap } => BackendError::ObjectTooLarge {
                    actual_size: *actual_size,
                    cap: *cap,
                },
                BackendError::InvalidRange { offset, size } => BackendError::InvalidRange {
                    offset: *offset,
                    size: *size,
                },
                BackendError::AlreadyExists => BackendError::AlreadyExists,
                BackendError::ReadOnly => BackendError::ReadOnly,
                BackendError::SourceChanged => BackendError::SourceChanged,
                BackendError::Unavailable(s) => BackendError::Unavailable(s.clone()),
                BackendError::Provider {
                    inner_code,
                    message,
                } => BackendError::Provider {
                    inner_code: inner_code.clone(),
                    message: message.clone(),
                },
            }
        }
    }
}

#[cfg(test)]
mod backend_tests {
    use super::mock::*;
    use super::*;

    /// A scan that stops inside a page goes on after the object it stopped at, whatever was written and deleted
    /// since.
    #[tokio::test]
    async fn a_scan_goes_on_inside_a_page() {
        let files = (0..2_300).map(|n| (format!("{n:05}.txt"), 1));
        let bucket = MemoryBackend::with(files);
        let backend = Memory(bucket.clone());
        let (mut from, mut seen) = (None, Vec::new());
        // 1,000 a page, 300 a call.
        for calls in 1..20 {
            let mut visit = |objects: Vec<ObjectSummary>| {
                let whole = objects.len() <= 300;
                let took = objects.into_iter().take(300).map(|object| object.key);
                seen.extend(took);
                ControlFlow::Break(seen.last().filter(|_| !whole).cloned())
            };
            from = backend.scan(from, &mut visit).await.unwrap();
            match calls {
                1 => (0..150).for_each(|n| bucket.take(&format!("{n:05}.txt"))),
                2 => bucket.add("00001-new.txt", 1),
                _ => {}
            }
            if from.is_none() {
                break;
            }
        }
        assert_eq!(from, None);
        let all: Vec<String> = (0..2_300).map(|n| format!("{n:05}.txt")).collect();
        assert_eq!(seen, all);
        for not_ours in ["", "{}", "1", "00001.txt"] {
            let mut visit = |_: Vec<ObjectSummary>| ControlFlow::Continue(());
            let refused = backend.scan(Some(not_ours.into()), &mut visit).await;
            assert!(refused.is_err(), "{not_ours}");
        }
    }

    #[tokio::test]
    async fn mock_records_put_call() {
        let m = MockBackend::default();
        m.put(PutReq {
            key: "k".into(),
            body: vec![1, 2, 3],
            content_type: "text/plain".into(),
            cache_control: None,
            metadata: Default::default(),
            if_none_match: false,
        })
        .await
        .unwrap();
        let calls = m.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert!(matches!(calls[0], MockCall::Put(_)));
    }

    #[tokio::test]
    async fn mock_get_returns_not_found_by_default() {
        let m = MockBackend::default();
        let err = m
            .get(GetReq {
                key: "k".into(),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert!(matches!(err, BackendError::NotFound));
    }

    #[tokio::test]
    async fn mock_head_returns_not_found_by_default() {
        let m = MockBackend::default();
        let err = m
            .head(HeadReq {
                key: "k".into(),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert!(matches!(err, BackendError::NotFound));
    }

    #[tokio::test]
    async fn mock_head_records_call_and_returns_canned_response() {
        let m = MockBackend::default();
        let canned = HeadResp {
            metadata: None,
            checksum_sha256: None,
            checksum_type: None,
            content_type: "image/png".to_string(),
            cache_control: None,
            etag: "\"abc123\"".to_string(),
            last_modified: Utc::now(),
            size: 42,
            may_need_key: false,
        };
        m.responses.lock().unwrap().head = Some(Ok(canned.clone()));
        let resp = m
            .head(HeadReq {
                key: "img.png".into(),
                version_id: None,
                checksum_mode: false,
            })
            .await
            .unwrap();
        assert_eq!(resp.size, 42);
        assert_eq!(resp.content_type, "image/png");
        let calls = m.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert!(matches!(calls[0], MockCall::Head(_)));
    }
}
