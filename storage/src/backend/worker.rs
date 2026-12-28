//! A bucket served by another worker (`provider: worker`).
//!
//! Every object call is forwarded as an iii function call to
//! `<worker>::storage::<op>`: `putObject`, `getObject`, `headObject`,
//! `deleteObject`, `listObjects` and, optionally, `copyObject`. The serving
//! worker owns the service behind the bucket (a drive, a document store) and
//! its credentials; this backend holds none. Bodies travel as base64 in the
//! call, the way `storage::putObject` / `getObject` carry them, capped at
//! [`INLINE_BODY_CAP`] per call. The contract has no conditional write, so a
//! create-only one is refused here instead of forwarded. The README's "Worker
//! buckets" section is the contract.

use super::{
    Backend, BackendError, ByteRange, CopyReq, CopyResp, DeleteReq, DeleteResp, GetReq, GetResp,
    HeadReq, HeadResp, ListReq, ListResp, ObjectSummary, PresignPostReq, PresignPostResp,
    PresignReq, PresignResp, PutReq, PutResp,
};
use crate::handlers::{INLINE_BODY_CAP, decoded_len};
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::Arc;

/// Why a worker bucket refuses every signed URL, and what to use instead.
const NO_SIGNED_URLS: &str = "a worker bucket has no signed URLs; read and write it through storage::getObject and storage::putObject";

/// How long one forwarded call may take when the bucket does not say: under
/// the SDKs' default 30 s call timeout, so a caller of a single-call
/// `storage::*` function hears the provider's timeout rather than its own.
pub const DEFAULT_TIMEOUT_MS: u64 = 25_000;

/// A create-only write (`if_none_match`) to a worker bucket. The provider
/// contract has no conditional write, and a provider that ignored the
/// condition would replace the object: refused here, before any call.
fn create_only_unsupported() -> BackendError {
    BackendError::Provider {
        inner_code: Some("IF_NONE_MATCH_UNSUPPORTED".into()),
        message: "a worker bucket has no create-only writes (`if_none_match`); nothing was written"
            .into(),
    }
}

/// The engine's code for a call to a function no worker serves.
const FUNCTION_NOT_FOUND: &str = "function_not_found";

/// Calls an iii function: the engine connection in the worker, a stub in
/// tests.
#[async_trait]
pub trait FunctionCaller: Send + Sync {
    async fn call_function(
        &self,
        function_id: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> Result<Value, iii_sdk::Error>;
}

#[async_trait]
impl FunctionCaller for iii_sdk::IIIClient {
    async fn call_function(
        &self,
        function_id: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> Result<Value, iii_sdk::Error> {
        iii_sdk::IIIClient::call(
            self,
            iii_sdk::CallRequest {
                timeout_ms: Some(timeout_ms),
                ..iii_sdk::CallRequest::new(function_id, payload)
            },
        )
        .await
    }
}

pub struct WorkerBackend {
    caller: Arc<dyn FunctionCaller>,
    /// The serving worker: the first segment of every function id.
    worker: String,
    /// The provider-side bucket, sent as `bucket` in every call.
    bucket: String,
    timeout_ms: u64,
}

impl WorkerBackend {
    pub fn new(
        caller: Arc<dyn FunctionCaller>,
        worker: String,
        bucket: String,
        timeout_ms: Option<u64>,
    ) -> Self {
        Self {
            caller,
            worker,
            bucket,
            timeout_ms: timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS),
        }
    }

    fn function_id(&self, op: &str) -> String {
        format!("{}::storage::{op}", self.worker)
    }

    /// Call `<worker>::storage::<op>` and decode its reply. A reply holding
    /// `error` is the provider's failure ([`provider_failure`]); a function
    /// no worker serves is [`BackendError::Unavailable`]. The engine names the
    /// missing function in its message, so a provider that is running but
    /// passes on another function's `function_not_found` is a provider
    /// error, not an unavailable bucket.
    async fn invoke<T: DeserializeOwned>(
        &self,
        op: &str,
        payload: Value,
        context: Failure,
    ) -> Result<T, BackendError> {
        let function_id = self.function_id(op);
        let reply = match self
            .caller
            .call_function(&function_id, payload, self.timeout_ms)
            .await
        {
            Ok(reply) => reply,
            Err(iii_sdk::Error::Remote { code, message, .. })
                if code.eq_ignore_ascii_case(FUNCTION_NOT_FOUND)
                    && names_function(&message, &function_id) =>
            {
                return Err(BackendError::Unavailable(format!(
                    "no worker serves `{function_id}`; is the `{}` worker running?",
                    self.worker
                )));
            }
            Err(iii_sdk::Error::Timeout) => {
                return Err(BackendError::Provider {
                    inner_code: Some("TIMEOUT".into()),
                    message: format!(
                        "`{function_id}` did not answer within {} ms",
                        self.timeout_ms
                    ),
                });
            }
            Err(iii_sdk::Error::Remote { code, message, .. }) => {
                return Err(BackendError::Provider {
                    inner_code: Some(code),
                    message: format!("`{function_id}` failed: {message}"),
                });
            }
            Err(other) => {
                return Err(BackendError::Provider {
                    inner_code: None,
                    message: format!("`{function_id}` failed: {other}"),
                });
            }
        };
        if let Some(error) = reply.get("error").filter(|error| !error.is_null()) {
            return Err(provider_failure(&function_id, error, context));
        }
        serde_path_to_error::deserialize(reply).map_err(|error| {
            invalid_reply(
                &function_id,
                format!(
                    "`{}`: {}",
                    error.path(),
                    crate::config::sanitize_serde_error(&error.inner().to_string())
                ),
            )
        })
    }

    fn payload(&self, fields: Value) -> Value {
        let mut payload = Map::new();
        payload.insert("bucket".into(), Value::String(self.bucket.clone()));
        if let Value::Object(fields) = fields {
            for (key, value) in fields {
                if !value.is_null() {
                    payload.insert(key, value);
                }
            }
        }
        Value::Object(payload)
    }
}

/// Whether an engine `function_not_found` message is about `function_id`
/// (`Function <id> not found in namespace <ns>.`) rather than a function the
/// provider called itself.
fn names_function(message: &str, function_id: &str) -> bool {
    message
        .split(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '`'))
        .any(|word| word.trim_end_matches(['.', ',', ':', ';']) == function_id)
}

/// What a request asked for, so a provider's failure maps to the same error a
/// built-in backend would give.
#[derive(Debug, Clone, Copy, Default)]
struct Failure {
    /// The byte limit storage holds the call to: `max_bytes` on a read, the
    /// inline cap on a write. `None` (a copy inside the provider) has none.
    cap: Option<u64>,
    /// The offset of a ranged read.
    offset: Option<u64>,
    /// The length of a ranged read: no span it covers is longer.
    length: Option<u64>,
    /// The length of the body a write sent: the size of what was refused.
    body: Option<u64>,
    /// The call moves bytes (get, put, copy): only then can it be too large.
    sized: bool,
}

/// The `error` of a provider's reply: `{ code, message?, size?, cap? }`.
#[derive(Debug, Deserialize)]
struct ErrorReply {
    code: String,
    /// `null` is no message (a Python provider's `None`).
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    size: Option<u64>,
    /// `OBJECT_TOO_LARGE`: the service's own limit, when lower than the cap
    /// storage sent.
    #[serde(default)]
    cap: Option<u64>,
}

/// A provider's answer to `copyObject` when it cannot copy between those two
/// buckets itself: storage copies through itself instead.
const COPY_UNSUPPORTED: &str = "COPY_UNSUPPORTED";

/// Map a provider's `error` to the backend error a built-in provider would
/// raise. The codes are the ones `storage::*` itself answers with; any other
/// code is a `PROVIDER_ERROR` carrying it as `inner_code`.
fn provider_failure(function_id: &str, error: &Value, context: Failure) -> BackendError {
    let error: ErrorReply = match serde_path_to_error::deserialize(error.clone()) {
        Ok(error) => error,
        Err(failure) => {
            let path = failure.path().to_string();
            let reason = crate::config::sanitize_serde_error(&failure.inner().to_string());
            return invalid_reply(
                function_id,
                if path.is_empty() || path == "." {
                    format!("`error`: {reason}")
                } else {
                    format!("`error.{path}`: {reason}")
                },
            );
        }
    };
    let message = error.message.unwrap_or_default();
    // A provider's own limit only ever lowers the cap storage holds the call
    // to; where storage holds it to none, only the provider's own counts.
    let cap = match (context.cap, error.cap) {
        (Some(sent), Some(own)) => Some(own.min(sent)),
        (sent, own) => sent.or(own),
    };
    match (error.code.as_str(), error.size) {
        ("OBJECT_NOT_FOUND", _) => BackendError::NotFound,
        ("PROVIDER_AUTH_FAILED", _) => BackendError::AuthFailed(message),
        // Too large is only true of a size past the cap: a caller that
        // trims to the cap must then succeed.
        // It must also be the size of what was asked: the body a write sent,
        // no more than a ranged read's length.
        ("OBJECT_TOO_LARGE", Some(size))
            if context.sized
                && cap.is_some_and(|cap| size > cap)
                && context.body.is_none_or(|body| body == size)
                && context.length.is_none_or(|length| size <= length)
                // No object has more than `u64::MAX - offset` bytes past it.
                && context.offset.is_none_or(|offset| size <= u64::MAX - offset) =>
        {
            BackendError::ObjectTooLarge {
                actual_size: size,
                cap: cap.unwrap_or_default(),
            }
        }
        // Only an offset past the end is an invalid range.
        ("INVALID_RANGE", Some(size)) if context.offset.is_some_and(|offset| offset > size) => {
            BackendError::InvalidRange {
                offset: context.offset.unwrap_or_default(),
                size,
            }
        }
        _ => BackendError::Provider {
            inner_code: Some(error.code),
            message,
        },
    }
}

fn invalid_reply(function_id: &str, why: String) -> BackendError {
    BackendError::Provider {
        inner_code: Some("INVALID_REPLY".into()),
        message: format!("`{function_id}` answered outside the storage provider contract: {why}"),
    }
}

#[derive(Debug, Deserialize)]
struct WriteReply {
    etag: String,
    size: u64,
    #[serde(default)]
    version_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GetReply {
    body_base64: String,
    content_type: String,
    etag: String,
    last_modified: DateTime<Utc>,
    size: u64,
    #[serde(default)]
    offset: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct HeadReply {
    content_type: String,
    etag: String,
    last_modified: DateTime<Utc>,
    size: u64,
    #[serde(default)]
    metadata: Option<HashMap<String, String>>,
    #[serde(default)]
    cache_control: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DeleteReply {
    deleted: bool,
}

#[derive(Debug, Deserialize)]
struct ListReply {
    objects: Vec<ObjectReply>,
    common_prefixes: Vec<String>,
    #[serde(default)]
    next_cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ObjectReply {
    key: String,
    etag: String,
    size: u64,
    last_modified: DateTime<Utc>,
    #[serde(default)]
    content_type: Option<String>,
}

#[async_trait]
impl Backend for WorkerBackend {
    async fn put(&self, req: PutReq) -> Result<PutResp, BackendError> {
        if req.if_none_match {
            return Err(create_only_unsupported());
        }
        let size = req.body.len() as u64;
        // One call carries the whole body; past the inline cap the engine
        // message would not hold it.
        ByteRange::check_cap(0, size, Some(INLINE_BODY_CAP))?;
        let reply: WriteReply = self
            .invoke(
                "putObject",
                self.payload(json!({
                    "key": req.key,
                    "body_base64": B64.encode(&req.body),
                    "content_type": req.content_type,
                    "cache_control": req.cache_control,
                    "metadata": req.metadata,
                })),
                // One call carries at most the inline cap.
                Failure {
                    cap: Some(INLINE_BODY_CAP),
                    body: Some(size),
                    sized: true,
                    ..Failure::default()
                },
            )
            .await
            // A write creates the object: "not found" can only mean the
            // place it goes, which is not the missing object callers (and a
            // copy's source) would be told about.
            .map_err(|error| match error {
                BackendError::NotFound => BackendError::Provider {
                    inner_code: Some("OBJECT_NOT_FOUND".into()),
                    message: format!(
                        "`{}` found nothing where it was asked to write",
                        self.function_id("putObject")
                    ),
                },
                other => other,
            })?;
        // The receipt must describe the write: a provider that reports
        // another size did not store these bytes as sent.
        if reply.size != size {
            return Err(invalid_reply(
                &self.function_id("putObject"),
                format!(
                    "`size` is {} where the body sent was {size} bytes",
                    reply.size
                ),
            ));
        }
        Ok(PutResp {
            etag: reply.etag,
            size: reply.size,
            version_id: reply.version_id,
        })
    }

    async fn read_object(&self, req: GetReq) -> Result<GetResp, BackendError> {
        let cap = req
            .max_inline_bytes
            .map_or(INLINE_BODY_CAP, |cap| cap.min(INLINE_BODY_CAP));
        let context = Failure {
            cap: Some(cap),
            offset: req.range.map(|range| range.offset),
            length: req.range.and_then(|range| range.length),
            sized: true,
            ..Failure::default()
        };
        let reply: GetReply = self
            .invoke(
                "getObject",
                self.payload(json!({
                    "key": req.key,
                    "version_id": req.version_id,
                    "offset": req.range.map(|range| range.offset),
                    "length": req.range.and_then(|range| range.length),
                    "max_bytes": cap,
                })),
                context,
            )
            .await?;
        let function_id = self.function_id("getObject");
        // Hold the provider to exactly what was asked: starting at the
        // requested offset, every byte of the span its `size` implies, and
        // no more than the cap. A short or shifted body would be a truncated
        // copy or a corrupted download.
        let offset = req.range.map_or(0, |range| range.offset);
        if reply.offset.is_some_and(|answered| answered != offset) {
            return Err(invalid_reply(
                &function_id,
                "`offset` is not the requested offset".into(),
            ));
        }
        let (start, end) = match req.range {
            Some(range) => range.span(reply.size).map_err(|_| {
                invalid_reply(
                    &function_id,
                    "a body for an offset past the object's `size`; answer INVALID_RANGE".into(),
                )
            })?,
            None => (0, reply.size),
        };
        let span = end - start;
        ByteRange::check_cap(start, end, Some(cap))?;
        // Before allocating: the encoded length gives the decoded length.
        let holds = |len: u64| {
            invalid_reply(
                &function_id,
                format!("`body_base64` holds {len} bytes where the request covers {span}"),
            )
        };
        let encoded = decoded_len(&reply.body_base64);
        if encoded != span {
            return Err(holds(encoded));
        }
        let body = B64
            .decode(reply.body_base64.as_bytes())
            .map_err(|_| invalid_reply(&function_id, "`body_base64` is not base64".into()))?;
        if body.len() as u64 != span {
            return Err(holds(body.len() as u64));
        }
        Ok(GetResp {
            body,
            content_type: reply.content_type,
            etag: reply.etag,
            last_modified: reply.last_modified,
            size: reply.size,
            offset,
            headers: None,
        })
    }

    async fn head_object(&self, req: HeadReq) -> Result<HeadResp, BackendError> {
        let reply: HeadReply = self
            .invoke(
                "headObject",
                self.payload(json!({ "key": req.key, "version_id": req.version_id })),
                Failure::default(),
            )
            .await?;
        Ok(HeadResp {
            metadata: reply.metadata,
            checksum_sha256: None,
            checksum_type: None,
            content_type: reply.content_type,
            cache_control: reply.cache_control,
            etag: reply.etag,
            last_modified: reply.last_modified,
            size: reply.size,
        })
    }

    async fn delete(&self, req: DeleteReq) -> Result<DeleteResp, BackendError> {
        let reply: Result<DeleteReply, BackendError> = self
            .invoke(
                "deleteObject",
                self.payload(json!({ "key": req.key, "version_id": req.version_id })),
                Failure::default(),
            )
            .await;
        match reply {
            Ok(reply) => Ok(DeleteResp {
                deleted: reply.deleted,
            }),
            // Deleting is idempotent: a missing object was not deleted.
            Err(BackendError::NotFound) => Ok(DeleteResp { deleted: false }),
            Err(error) => Err(error),
        }
    }

    fn max_put_bytes(&self) -> Option<u64> {
        Some(INLINE_BODY_CAP)
    }

    async fn list(&self, req: ListReq) -> Result<ListResp, BackendError> {
        let reply: ListReply = self
            .invoke(
                "listObjects",
                self.payload(json!({
                    "prefix": req.prefix,
                    "delimiter": req.delimiter,
                    "cursor": req.cursor,
                    "limit": req.limit,
                })),
                Failure::default(),
            )
            .await?;
        let function_id = self.function_id("listObjects");
        // An empty continuation reads as "no more pages" to every caller.
        if reply.next_cursor.as_deref() == Some("") {
            return Err(invalid_reply(
                &function_id,
                "`next_cursor` is empty; leave it out when no page follows".into(),
            ));
        }
        // A cursor handed back unchanged would page forever.
        if reply.next_cursor.is_some() && reply.next_cursor == req.cursor {
            return Err(invalid_reply(
                &function_id,
                "`next_cursor` is the cursor this page was asked from".into(),
            ));
        }
        if reply.objects.len() + reply.common_prefixes.len() > req.limit as usize {
            return Err(invalid_reply(
                &function_id,
                format!("more than `limit` ({}) entries", req.limit),
            ));
        }
        if reply
            .objects
            .iter()
            .map(|object| &object.key)
            .chain(&reply.common_prefixes)
            .any(|key| !key.starts_with(&req.prefix))
        {
            return Err(invalid_reply(
                &function_id,
                "an entry outside the requested `prefix`".into(),
            ));
        }
        Ok(ListResp {
            objects: reply
                .objects
                .into_iter()
                .map(|object| ObjectSummary {
                    key: object.key,
                    etag: object.etag,
                    size: object.size,
                    last_modified: object.last_modified,
                    content_type: object.content_type,
                })
                .collect(),
            common_prefixes: reply.common_prefixes,
            next_cursor: reply.next_cursor,
        })
    }

    async fn presign(&self, _req: PresignReq) -> Result<PresignResp, BackendError> {
        Err(BackendError::PresignUnsupported(NO_SIGNED_URLS.into()))
    }

    async fn presign_post(&self, _req: PresignPostReq) -> Result<PresignPostResp, BackendError> {
        Err(BackendError::PresignUnsupported(NO_SIGNED_URLS.into()))
    }

    /// Copy inside the serving worker when the source bucket is served by the
    /// same worker and it registers `copyObject`; otherwise `None`, and
    /// `storage::copyObject` copies through this worker.
    async fn copy_from(
        &self,
        source: &dyn Backend,
        req: &CopyReq,
    ) -> Result<Option<CopyResp>, BackendError> {
        // Whatever the source: a copy through storage ends in a `put`.
        if req.if_none_match {
            return Err(create_only_unsupported());
        }
        let Some(source) = source.as_any().downcast_ref::<WorkerBackend>() else {
            return Ok(None);
        };
        if source.worker != self.worker {
            return Ok(None);
        }
        let result: Result<WriteReply, BackendError> = self
            .invoke(
                "copyObject",
                self.payload(json!({
                    "source_bucket": source.bucket,
                    "source_key": req.source_key,
                    "key": req.key,
                    "content_type": req.content_type,
                    "cache_control": req.cache_control,
                    "metadata": req.metadata,
                })),
                Failure {
                    sized: true,
                    ..Failure::default()
                },
            )
            .await;
        match result {
            Ok(reply) => Ok(Some(CopyResp {
                etag: reply.etag,
                size: reply.size,
                version_id: reply.version_id,
            })),
            // `copyObject` is optional, and a provider may decline a pair
            // of buckets: the copy goes through this worker.
            Err(BackendError::Unavailable(_)) => Ok(None),
            Err(BackendError::Provider {
                inner_code: Some(code),
                ..
            }) if code == COPY_UNSUPPORTED => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn provider(&self) -> &'static str {
        "worker"
    }

    fn direct_downloads(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Answers every call with one canned reply and records what it got.
    struct Canned {
        reply: Result<Value, iii_sdk::Error>,
        calls: Mutex<Vec<(String, Value, u64)>>,
    }

    impl Canned {
        fn new(reply: Result<Value, iii_sdk::Error>) -> Arc<Self> {
            Arc::new(Self {
                reply,
                calls: Mutex::new(Vec::new()),
            })
        }
    }

    #[async_trait]
    impl FunctionCaller for Canned {
        async fn call_function(
            &self,
            function_id: &str,
            payload: Value,
            timeout_ms: u64,
        ) -> Result<Value, iii_sdk::Error> {
            self.calls
                .lock()
                .unwrap()
                .push((function_id.to_string(), payload, timeout_ms));
            self.reply.clone()
        }
    }

    fn backend(caller: Arc<Canned>) -> WorkerBackend {
        WorkerBackend::new(caller, "drive".into(), "files".into(), None)
    }

    fn get(key: &str) -> GetReq {
        GetReq {
            key: key.into(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn calls_go_to_the_workers_storage_functions_with_the_bucket() {
        let caller = Canned::new(Ok(json!({ "deleted": true })));
        let b = backend(caller.clone());
        b.delete(DeleteReq {
            key: "a/b.txt".into(),
            version_id: None,
        })
        .await
        .unwrap();
        let calls = caller.calls.lock().unwrap();
        assert_eq!(calls[0].0, "drive::storage::deleteObject");
        assert_eq!(calls[0].1, json!({ "bucket": "files", "key": "a/b.txt" }));
        assert_eq!(calls[0].2, DEFAULT_TIMEOUT_MS);
    }

    #[tokio::test]
    async fn a_missing_function_is_an_unavailable_bucket() {
        let caller = Canned::new(Err(iii_sdk::Error::Remote {
            code: "function_not_found".into(),
            message: "Function drive::storage::getObject not found in namespace default.".into(),
            stacktrace: None,
            details: None,
        }));
        let err = backend(caller).read_object(get("k")).await.unwrap_err();
        match err {
            BackendError::Unavailable(message) => {
                assert!(message.contains("drive::storage::getObject"), "{message}")
            }
            other => panic!("expected Unavailable, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_running_provider_missing_another_function_is_a_provider_error() {
        // The provider's own call to a function nobody serves, passed on.
        let caller = Canned::new(Err(iii_sdk::Error::Remote {
            code: "function_not_found".into(),
            message: "Function secrets::resolve not found in namespace default.".into(),
            stacktrace: None,
            details: None,
        }));
        let err = backend(caller).read_object(get("k")).await.unwrap_err();
        match err {
            BackendError::Provider { inner_code, .. } => {
                assert_eq!(inner_code.as_deref(), Some("function_not_found"))
            }
            other => panic!("expected Provider, got {other:?}"),
        }
        assert!(names_function(
            "Function 'a.b::storage::x' is gone.",
            "a.b::storage::x"
        ));
        assert!(!names_function(
            "Function a.b::storage::xy not found",
            "a.b::storage::x"
        ));
        // The SDK's own answer for a function it no longer hosts names none:
        // nothing says it is this one, so it stays a provider error.
        assert!(!names_function("Function not found", "a.b::storage::x"));
    }

    fn object(body: &[u8], size: u64, offset: Option<u64>) -> Value {
        let mut reply = json!({
            "body_base64": B64.encode(body),
            "content_type": "text/plain",
            "etag": "e",
            "last_modified": "2026-01-01T00:00:00Z",
            "size": size,
        });
        if let Some(offset) = offset {
            reply["offset"] = json!(offset);
        }
        reply
    }

    async fn invalid(reply: Value, req: GetReq) -> String {
        match backend(Canned::new(Ok(reply)))
            .read_object(req)
            .await
            .unwrap_err()
        {
            BackendError::Provider {
                inner_code,
                message,
            } if inner_code.as_deref() == Some("INVALID_REPLY") => message,
            other => panic!("expected INVALID_REPLY, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_short_or_shifted_body_is_refused() {
        // Fewer bytes than the whole object.
        let message = invalid(object(b"abc", 10, None), get("k")).await;
        assert!(message.contains("holds 3 bytes"), "{message}");
        let ranged = |offset, length| GetReq {
            key: "k".into(),
            range: Some(ByteRange { offset, length }),
            ..Default::default()
        };
        // Another offset than the one asked for.
        let message = invalid(object(b"ab", 10, Some(0)), ranged(4, Some(2))).await;
        assert!(message.contains("`offset`"), "{message}");
        // A short range.
        invalid(object(b"a", 10, Some(4)), ranged(4, Some(2))).await;
        // A body for an offset past the end.
        invalid(object(b"", 3, None), ranged(5, None)).await;
        // The exact span, clamped to the end, passes.
        let got = backend(Canned::new(Ok(object(b"ef", 6, Some(4)))))
            .read_object(ranged(4, Some(9)))
            .await
            .unwrap();
        assert_eq!((got.body, got.offset), (b"ef".to_vec(), 4));
    }

    #[tokio::test]
    async fn an_invalid_range_that_contradicts_the_request_is_a_provider_error() {
        let reply = || {
            Canned::new(Ok(
                json!({ "error": { "code": "INVALID_RANGE", "size": 10 } }),
            ))
        };
        // Offset 3 of a 10-byte object is inside it.
        let ranged = GetReq {
            key: "k".into(),
            range: Some(ByteRange {
                offset: 3,
                length: None,
            }),
            ..Default::default()
        };
        // And an unranged read has no offset to be past the end.
        for req in [ranged, get("k")] {
            let err = backend(reply()).read_object(req).await.unwrap_err();
            assert!(
                matches!(&err, BackendError::Provider { inner_code: Some(code), .. } if code == "INVALID_RANGE"),
                "{err:?}"
            );
        }
    }

    #[tokio::test]
    async fn more_bytes_than_the_span_is_invalid_not_too_large() {
        // A ranged read of 4 bytes answered with the whole 11-byte object.
        let message = invalid(
            object(b"hello world", 11, Some(0)),
            GetReq {
                key: "k".into(),
                range: Some(ByteRange {
                    offset: 0,
                    length: Some(4),
                }),
                ..Default::default()
            },
        )
        .await;
        assert!(
            message.contains("holds 11 bytes where the request covers 4"),
            "{message}"
        );
        // An unranged read whose body is longer than the `size` it reports.
        let message = invalid(object(b"hello world", 5, None), get("k")).await;
        assert!(
            message.contains("holds 11 bytes where the request covers 5"),
            "{message}"
        );
    }

    #[tokio::test]
    async fn a_missing_object_deletes_as_not_deleted() {
        let caller = Canned::new(Ok(json!({ "error": { "code": "OBJECT_NOT_FOUND" } })));
        let deleted = backend(caller)
            .delete(DeleteReq {
                key: "k".into(),
                version_id: None,
            })
            .await
            .unwrap();
        assert!(!deleted.deleted);
    }

    #[tokio::test]
    async fn a_copy_too_large_is_measured_against_the_providers_own_cap() {
        let copy = |error: Value| async move {
            let caller = Canned::new(Ok(json!({ "error": error })));
            let a = backend(caller.clone());
            let b = WorkerBackend::new(caller, "drive".into(), "other".into(), None);
            a.copy_from(
                &b,
                &CopyReq {
                    source_key: "x".into(),
                    key: "y".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap_err()
        };
        // A copy inside the provider is not held to the 10 MiB of one call.
        let err = copy(json!({ "code": "OBJECT_TOO_LARGE", "size": 150, "cap": 100 })).await;
        assert!(
            matches!(
                err,
                BackendError::ObjectTooLarge {
                    actual_size: 150,
                    cap: 100
                }
            ),
            "{err:?}"
        );
        // Without its own cap there is nothing to report: a provider error.
        let err = copy(json!({ "code": "OBJECT_TOO_LARGE", "size": 150 })).await;
        assert!(
            matches!(&err, BackendError::Provider { inner_code: Some(code), .. } if code == "OBJECT_TOO_LARGE"),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn a_provider_may_decline_a_copy() {
        let caller = Canned::new(Ok(json!({ "error": { "code": "COPY_UNSUPPORTED" } })));
        let a = backend(caller.clone());
        let b = WorkerBackend::new(caller.clone(), "drive".into(), "other".into(), None);
        let copied = a
            .copy_from(
                &b,
                &CopyReq {
                    source_key: "x".into(),
                    key: "y".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(copied.is_none());
        let other_worker = WorkerBackend::new(caller.clone(), "box".into(), "b".into(), None);
        assert!(
            a.copy_from(&other_worker, &CopyReq::default())
                .await
                .unwrap()
                .is_none()
        );
        // Only the same worker was asked.
        assert_eq!(caller.calls.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_listing_is_held_to_its_limit_and_prefix() {
        let entry = |key: &str| json!({ "key": key, "etag": "e", "size": 1, "last_modified": "2026-01-01T00:00:00Z" });
        let list = |prefix: &str, limit| ListReq {
            prefix: prefix.into(),
            delimiter: None,
            cursor: None,
            limit,
        };
        let reply = json!({ "objects": [entry("a/1"), entry("a/2")], "common_prefixes": [] });
        let over = backend(Canned::new(Ok(reply.clone())))
            .list(list("a/", 1))
            .await
            .unwrap_err();
        assert!(format!("{over:?}").contains("INVALID_REPLY"), "{over:?}");
        let outside = backend(Canned::new(Ok(reply.clone())))
            .list(list("b/", 5))
            .await
            .unwrap_err();
        assert!(
            format!("{outside:?}").contains("INVALID_REPLY"),
            "{outside:?}"
        );
        let fine = backend(Canned::new(Ok(reply)))
            .list(list("a/", 2))
            .await
            .unwrap();
        assert_eq!(fine.objects.len(), 2);
        let stuck = backend(Canned::new(Ok(json!({
            "objects": [], "common_prefixes": [], "next_cursor": "c1"
        }))))
        .list(ListReq {
            cursor: Some("c1".into()),
            ..list("", 2)
        })
        .await
        .unwrap_err();
        assert!(format!("{stuck:?}").contains("`next_cursor`"), "{stuck:?}");
        let missing_field = backend(Canned::new(Ok(json!({ "objects": [] }))))
            .list(list("", 2))
            .await
            .unwrap_err();
        assert!(
            format!("{missing_field:?}").contains("common_prefixes"),
            "{missing_field:?}"
        );
    }

    #[tokio::test]
    async fn provider_errors_map_to_storage_errors() {
        let cases = [
            (json!({ "code": "OBJECT_NOT_FOUND" }), "NotFound"),
            (
                json!({ "code": "PROVIDER_AUTH_FAILED", "message": "token expired" }),
                "AuthFailed",
            ),
            (
                json!({ "code": "OBJECT_TOO_LARGE", "size": 99 }),
                "ObjectTooLarge",
            ),
            (
                json!({ "code": "INVALID_RANGE", "size": 3 }),
                "InvalidRange",
            ),
            (
                json!({ "code": "RATE_LIMITED", "message": "slow down" }),
                "Provider",
            ),
            (json!("nope"), "Provider"),
        ];
        for (error, expected) in cases {
            let caller = Canned::new(Ok(json!({ "error": error })));
            let err = backend(caller)
                .read_object(GetReq {
                    key: "k".into(),
                    max_inline_bytes: Some(10),
                    range: Some(ByteRange {
                        offset: 7,
                        length: None,
                    }),
                    ..Default::default()
                })
                .await
                .unwrap_err();
            let name = format!("{err:?}");
            assert!(name.starts_with(expected), "{error} → {name}");
            match err {
                BackendError::ObjectTooLarge { actual_size, cap } => {
                    assert_eq!((actual_size, cap), (99, 10))
                }
                BackendError::InvalidRange { offset, size } => assert_eq!((offset, size), (7, 3)),
                _ => {}
            }
        }
    }

    #[tokio::test]
    async fn a_get_never_asks_for_more_than_the_inline_cap() {
        let caller = Canned::new(Ok(json!({
            "body_base64": B64.encode(b"hello"),
            "content_type": "text/plain",
            "etag": "e",
            "last_modified": "2026-01-01T00:00:00Z",
            "size": 5
        })));
        let b = backend(caller.clone());
        let got = b
            .read_object(GetReq {
                key: "k".into(),
                max_inline_bytes: Some(u64::MAX),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(got.body, b"hello");
        assert_eq!(
            caller.calls.lock().unwrap()[0].1["max_bytes"],
            INLINE_BODY_CAP
        );
    }

    #[tokio::test]
    async fn a_reply_with_more_bytes_than_asked_is_refused() {
        let caller = Canned::new(Ok(json!({
            "body_base64": B64.encode(b"hello world"),
            "content_type": "text/plain",
            "etag": "e",
            "last_modified": "2026-01-01T00:00:00Z",
            "size": 11
        })));
        let err = backend(caller)
            .read_object(GetReq {
                key: "k".into(),
                max_inline_bytes: Some(4),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            BackendError::ObjectTooLarge {
                actual_size: 11,
                cap: 4
            }
        ));
    }

    #[tokio::test]
    async fn a_padded_body_exactly_at_the_cap_is_accepted() {
        // "abcd" is `YWJjZA==`: two padding characters, four bytes.
        let caller = Canned::new(Ok(object(b"abcd", 4, None)));
        let got = backend(caller)
            .read_object(GetReq {
                key: "k".into(),
                max_inline_bytes: Some(4),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(got.body, b"abcd");
    }

    #[tokio::test]
    async fn a_body_over_the_cap_is_refused_before_it_is_decoded() {
        let over = |body_base64: &str| {
            let mut reply = object(b"", 5, None);
            reply["body_base64"] = json!(body_base64);
            reply
        };
        let get = || GetReq {
            key: "k".into(),
            max_inline_bytes: Some(4),
            ..Default::default()
        };
        // One byte over: "abcde" is `YWJjZGU=`.
        let err = backend(Canned::new(Ok(over("YWJjZGU="))))
            .read_object(get())
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                BackendError::ObjectTooLarge {
                    actual_size: 5,
                    cap: 4
                }
            ),
            "{err:?}"
        );
        // Not base64 at all, yet refused for the size it claims: it was never
        // decoded.
        let err = backend(Canned::new(Ok(over("!!!!!!!="))))
            .read_object(get())
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                BackendError::ObjectTooLarge {
                    actual_size: 5,
                    cap: 4
                }
            ),
            "{err:?}"
        );
        // A size within the cap with a longer body that is not base64: the
        // encoded length alone gives it away, before any decoding.
        let mut within = object(b"", 4, None);
        within["body_base64"] = json!("!!!!!!!=");
        let message = invalid(within, get()).await;
        assert!(
            message.contains("holds 5 bytes where the request covers 4"),
            "{message}"
        );
        assert!(!message.contains("not base64"), "{message}");
    }

    #[tokio::test]
    async fn a_reply_outside_the_contract_names_the_field_not_the_value() {
        let caller = Canned::new(Ok(json!({ "etag": "secret-looking", "size": "big" })));
        let err = backend(caller)
            .put(PutReq {
                key: "k".into(),
                body: b"x".to_vec(),
                content_type: "text/plain".into(),
                cache_control: None,
                metadata: HashMap::new(),
                if_none_match: false,
            })
            .await
            .unwrap_err();
        match err {
            BackendError::Provider {
                inner_code,
                message,
            } => {
                assert_eq!(inner_code.as_deref(), Some("INVALID_REPLY"));
                assert!(message.contains("`size`"), "{message}");
                assert!(!message.contains("big"), "{message}");
            }
            other => panic!("expected Provider, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_body_past_the_inline_cap_is_refused_before_the_call() {
        let caller = Canned::new(Ok(json!({})));
        let err = backend(caller.clone())
            .put(PutReq {
                key: "k".into(),
                body: vec![0; INLINE_BODY_CAP as usize + 1],
                content_type: "application/octet-stream".into(),
                cache_control: None,
                metadata: HashMap::new(),
                if_none_match: false,
            })
            .await
            .unwrap_err();
        assert!(matches!(err, BackendError::ObjectTooLarge { .. }));
        assert!(caller.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_provider_cap_never_raises_the_one_storage_sent() {
        let too_large = |cap: u64| {
            Canned::new(Ok(json!({
                "error": { "code": "OBJECT_TOO_LARGE", "size": 99, "cap": cap }
            })))
        };
        let get = || GetReq {
            key: "k".into(),
            max_inline_bytes: Some(10),
            ..Default::default()
        };
        // Lower than what storage sent: the service's own limit is reported.
        let err = backend(too_large(5)).read_object(get()).await.unwrap_err();
        assert!(
            matches!(
                err,
                BackendError::ObjectTooLarge {
                    actual_size: 99,
                    cap: 5
                }
            ),
            "{err:?}"
        );
        // Higher: storage's cap stands.
        let err = backend(too_large(50)).read_object(get()).await.unwrap_err();
        assert!(
            matches!(
                err,
                BackendError::ObjectTooLarge {
                    actual_size: 99,
                    cap: 10
                }
            ),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn too_large_within_the_cap_is_a_provider_error() {
        // A 6-byte put refused as too large, with no lower `cap` given: the
        // 10 MiB storage would report holds 6 bytes, so the provider's limit
        // is unknown and the caller cannot trim to fit.
        let caller = Canned::new(Ok(json!({
            "error": { "code": "OBJECT_TOO_LARGE", "size": 6, "message": "over quota" }
        })));
        let err = backend(caller)
            .put(PutReq {
                key: "k".into(),
                body: b"abcdef".to_vec(),
                content_type: "text/plain".into(),
                cache_control: None,
                metadata: HashMap::new(),
                if_none_match: false,
            })
            .await
            .unwrap_err();
        match err {
            BackendError::Provider { inner_code, .. } => {
                assert_eq!(inner_code.as_deref(), Some("OBJECT_TOO_LARGE"))
            }
            other => panic!("expected PROVIDER_ERROR, got {other:?}"),
        }
        // With its own lower cap it is a real OBJECT_TOO_LARGE.
        let caller = Canned::new(Ok(json!({
            "error": { "code": "OBJECT_TOO_LARGE", "size": 6, "cap": 4 }
        })));
        let err = backend(caller)
            .put(PutReq {
                key: "k".into(),
                body: b"abcdef".to_vec(),
                content_type: "text/plain".into(),
                cache_control: None,
                metadata: HashMap::new(),
                if_none_match: false,
            })
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                BackendError::ObjectTooLarge {
                    actual_size: 6,
                    cap: 4
                }
            ),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn too_large_for_something_other_than_was_asked_is_a_provider_error() {
        let too_large = |size: u64| {
            Canned::new(Ok(
                json!({ "error": { "code": "OBJECT_TOO_LARGE", "size": size } }),
            ))
        };
        let is_provider_error = |err: BackendError| matches!(&err, BackendError::Provider { inner_code: Some(code), .. } if code == "OBJECT_TOO_LARGE");
        // A 6-byte put refused as 20 MiB.
        let err = backend(too_large(20 * 1024 * 1024))
            .put(PutReq {
                key: "k".into(),
                body: b"abcdef".to_vec(),
                content_type: "text/plain".into(),
                cache_control: None,
                metadata: HashMap::new(),
                if_none_match: false,
            })
            .await
            .unwrap_err();
        assert!(is_provider_error(err));
        // A 2 MiB ranged read refused with the 30 MiB of the whole object.
        let err = backend(too_large(30 * 1024 * 1024))
            .read_object(GetReq {
                key: "k".into(),
                range: Some(ByteRange {
                    offset: 0,
                    length: Some(2 * 1024 * 1024),
                }),
                max_inline_bytes: Some(1024 * 1024),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert!(is_provider_error(err));
        // The span asked for, over the cap: really too large.
        let err = backend(too_large(2 * 1024 * 1024))
            .read_object(GetReq {
                key: "k".into(),
                range: Some(ByteRange {
                    offset: 0,
                    length: Some(2 * 1024 * 1024),
                }),
                max_inline_bytes: Some(1024 * 1024),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert!(
            matches!(err, BackendError::ObjectTooLarge { .. }),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn an_error_without_a_message_is_still_read() {
        // `message: null` (a Python provider's `None`) is no message.
        let caller = Canned::new(Ok(
            json!({ "error": { "code": "OBJECT_NOT_FOUND", "message": null } }),
        ));
        let deleted = backend(caller)
            .delete(DeleteReq {
                key: "k".into(),
                version_id: None,
            })
            .await
            .unwrap();
        assert!(!deleted.deleted);
        // A malformed one names the field, not the value.
        let caller = Canned::new(Ok(
            json!({ "error": { "code": "X", "size": "secret-ish" } }),
        ));
        let err = backend(caller).read_object(get("k")).await.unwrap_err();
        let text = format!("{err:?}");
        assert!(
            text.contains("`error.size`") && !text.contains("secret-ish"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn too_large_from_a_call_without_a_body_is_a_provider_error() {
        let too_large = || {
            Canned::new(Ok(json!({
                "error": { "code": "OBJECT_TOO_LARGE", "size": 20971520, "cap": 10485760 }
            })))
        };
        let is_provider_error = |err: BackendError| matches!(&err, BackendError::Provider { inner_code: Some(code), .. } if code == "OBJECT_TOO_LARGE");
        let head = backend(too_large())
            .head_object(HeadReq {
                key: "k".into(),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert!(is_provider_error(head));
        let delete = backend(too_large())
            .delete(DeleteReq {
                key: "k".into(),
                version_id: None,
            })
            .await
            .unwrap_err();
        assert!(is_provider_error(delete));
        let list = backend(too_large())
            .list(ListReq {
                prefix: String::new(),
                delimiter: None,
                cursor: None,
                limit: 1,
            })
            .await
            .unwrap_err();
        assert!(is_provider_error(list));
    }

    #[tokio::test]
    async fn too_large_for_a_span_that_cannot_exist_is_a_provider_error() {
        // From offset u64::MAX no object has more than 0 bytes left.
        let caller = Canned::new(Ok(json!({
            "error": { "code": "OBJECT_TOO_LARGE", "size": 10485761 }
        })));
        let err = backend(caller)
            .read_object(GetReq {
                key: "k".into(),
                range: Some(ByteRange {
                    offset: u64::MAX,
                    length: None,
                }),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert!(
            matches!(&err, BackendError::Provider { inner_code: Some(code), .. } if code == "OBJECT_TOO_LARGE"),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn an_empty_next_cursor_is_refused() {
        // An empty continuation reads as "no more pages" to every caller.
        let caller = Canned::new(Ok(json!({
            "objects": [], "common_prefixes": [], "next_cursor": ""
        })));
        let err = backend(caller)
            .list(ListReq {
                prefix: String::new(),
                delimiter: None,
                cursor: None,
                limit: 1,
            })
            .await
            .unwrap_err();
        match err {
            BackendError::Provider {
                inner_code,
                message,
            } => {
                assert_eq!(inner_code.as_deref(), Some("INVALID_REPLY"));
                assert!(message.contains("`next_cursor` is empty"), "{message}");
            }
            other => panic!("expected INVALID_REPLY, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn not_found_on_a_put_is_a_provider_error() {
        let caller = Canned::new(Ok(json!({ "error": { "code": "OBJECT_NOT_FOUND" } })));
        let err = backend(caller)
            .put(PutReq {
                key: "k".into(),
                body: b"abc".to_vec(),
                content_type: "text/plain".into(),
                cache_control: None,
                metadata: HashMap::new(),
                if_none_match: false,
            })
            .await
            .unwrap_err();
        assert!(
            matches!(&err, BackendError::Provider { inner_code: Some(code), .. } if code == "OBJECT_NOT_FOUND"),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn a_put_whose_receipt_disagrees_with_the_body_is_refused() {
        let caller = Canned::new(Ok(json!({ "etag": "e", "size": 1 })));
        let err = backend(caller)
            .put(PutReq {
                key: "k".into(),
                body: b"abc".to_vec(),
                content_type: "text/plain".into(),
                cache_control: None,
                metadata: HashMap::new(),
                if_none_match: false,
            })
            .await
            .unwrap_err();
        match err {
            BackendError::Provider {
                inner_code,
                message,
            } => {
                assert_eq!(inner_code.as_deref(), Some("INVALID_REPLY"));
                assert!(message.contains("`size`"), "{message}");
            }
            other => panic!("expected INVALID_REPLY, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn presign_is_unsupported() {
        let caller = Canned::new(Ok(json!({})));
        let err = backend(caller)
            .presign(PresignReq {
                key: "k".into(),
                method: super::super::PresignMethod::Get,
                content_type: None,
                expires_in_seconds: 60,
                response_content_disposition: None,
                response_content_type: None,
                if_none_match: false,
            })
            .await
            .unwrap_err();
        assert!(matches!(err, BackendError::PresignUnsupported(_)));
        // presignPost points at putObject, not at another signed URL.
        let err = backend(Canned::new(Ok(json!({}))))
            .presign_post(PresignPostReq {
                key: "k".into(),
                content_type: "text/plain".into(),
                expires_in_seconds: 60,
                max_size_bytes: None,
            })
            .await
            .unwrap_err();
        match err {
            BackendError::PresignUnsupported(reason) => {
                assert!(reason.contains("storage::putObject"), "{reason}")
            }
            other => panic!("expected PresignUnsupported, got {other:?}"),
        }
    }
}
