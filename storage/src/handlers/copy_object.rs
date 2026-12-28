//! `storage::copyObject` — copy an object from one configured bucket (or
//! key) to another.
//!
//! When both buckets are reachable with one set of credentials (S3 or R2
//! buckets on the same endpoint and access key, or two `local` buckets) the
//! provider copies the object itself and the bytes never pass through the
//! worker, whatever their size; two buckets served by the same worker copy
//! inside it when it can. Any other pair is copied through the worker,
//! buffered, up to [`COPY_THROUGH_WORKER_CAP`], or less when the destination
//! takes less in one write (10 MiB for a worker bucket).

use super::{AppState, IfNoneMatch, ensure_absent, err_to_str, validate_key};
use crate::backend::{
    Backend, BackendError, CopyReq as BackendCopyReq, GetReq, HeadReq, PutReq as BackendPutReq,
    PutResp as BackendPutResp,
};
use crate::error::{StorageError, backend_error_to_storage};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Largest object copied through the worker, when the provider cannot copy
/// between the two buckets itself. The object is held in memory.
pub const COPY_THROUGH_WORKER_CAP: u64 = 64 * 1024 * 1024;

#[derive(Debug, Deserialize, JsonSchema)]
/// Copy `source_bucket`/`source_key` to `bucket`/`key`. Without
/// `content_type`, `cache_control` and `metadata`, the copy keeps the
/// source's; with any of them, those three are replaced (an unset content
/// type or metadata keeps the source's, an unset cache control is dropped).
pub struct CopyReq {
    pub source_bucket: String,
    pub source_key: String,
    pub bucket: String,
    pub key: String,
    pub content_type: Option<String>,
    pub cache_control: Option<String>,
    pub metadata: Option<HashMap<String, String>>,
    /// `"*"`: copy only when `bucket`/`key` holds no object
    /// (`OBJECT_EXISTS` otherwise, and nothing is written).
    #[serde(default)]
    pub if_none_match: Option<IfNoneMatch>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CopyResp {
    pub etag: String,
    pub size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_id: Option<String>,
    /// True when the provider copied the object itself; false when the
    /// bytes went through the worker.
    pub server_side: bool,
}

pub async fn handle_copy(state: &AppState, req: CopyReq) -> Result<CopyResp, String> {
    validate_key(&req.source_key).map_err(err_to_str)?;
    validate_key(&req.key).map_err(err_to_str)?;
    if req.source_bucket == req.bucket && req.source_key == req.key {
        return Err(err_to_str(StorageError::ConfigError {
            message: "the source and the destination are the same object".into(),
        }));
    }
    let source = state
        .backend(&req.source_bucket)
        .await
        .map_err(err_to_str)?;
    let target = state.writable(&req.bucket).await.map_err(err_to_str)?;
    if req.if_none_match.is_some() {
        ensure_absent(target.as_ref(), &req.bucket, &req.key)
            .await
            .map_err(err_to_str)?;
    }
    // A missing or replaced object is the source; an unreachable backend is
    // the bucket that raised it; any other failure is reported against the
    // destination, where the write happens.
    let fail = |error: BackendError, provider: &str, from_source: bool| {
        let (bucket, key) = match error {
            BackendError::NotFound | BackendError::SourceChanged => {
                (&req.source_bucket, &req.source_key)
            }
            BackendError::Unavailable(_) if from_source => (&req.source_bucket, &req.source_key),
            _ => (&req.bucket, &req.key),
        };
        err_to_str(backend_error_to_storage(error, provider, bucket, key))
    };
    let copy = BackendCopyReq {
        source_key: req.source_key.clone(),
        key: req.key.clone(),
        content_type: req.content_type.clone(),
        cache_control: req.cache_control.clone(),
        metadata: req.metadata.clone(),
        if_none_match: req.if_none_match.is_some(),
    };
    if let Some(done) = target
        .copy_from(source.as_ref(), &copy)
        .await
        .map_err(|error| fail(error, target.provider(), false))?
    {
        return Ok(CopyResp {
            etag: done.etag,
            size: done.size,
            version_id: done.version_id,
            server_side: true,
        });
    }

    let (written, _) = copy_through_worker(source.as_ref(), target.as_ref(), &copy)
        .await
        .map_err(|failure| fail(failure.error, failure.provider, failure.from_source))?;
    Ok(CopyResp {
        etag: written.etag,
        size: written.size,
        version_id: written.version_id,
        server_side: false,
    })
}

/// Why a copy through the worker failed, and on which side.
pub(crate) struct CopyFailure {
    pub error: BackendError,
    /// The provider it happened on.
    pub provider: &'static str,
    /// It happened reading the source, not writing the destination.
    pub from_source: bool,
}

/// Copy through the worker: read the source (at most
/// [`COPY_THROUGH_WORKER_CAP`] bytes, or what the target takes in one write
/// when that is less; held in memory) and write it to the target. Returns
/// the write and the ETag of the source version read.
pub(crate) async fn copy_through_worker(
    source: &dyn Backend,
    target: &dyn Backend,
    copy: &BackendCopyReq,
) -> Result<(BackendPutResp, String), CopyFailure> {
    let reading = |error| CopyFailure {
        error,
        provider: source.provider(),
        from_source: true,
    };
    // A destination that takes less in one write caps the read, before the
    // bytes are held.
    let cap = target
        .max_put_bytes()
        .map_or(COPY_THROUGH_WORKER_CAP, |max| {
            max.min(COPY_THROUGH_WORKER_CAP)
        });
    let read = source
        .read_object(GetReq {
            key: copy.source_key.clone(),
            max_inline_bytes: Some(cap),
            ..Default::default()
        })
        .await
        .map_err(reading)?;
    let (metadata, cache_control) = match (&copy.metadata, read.headers) {
        (Some(metadata), _) => (metadata.clone(), copy.cache_control.clone()),
        // As the providers' own copies: all the source's headers when the
        // request overrides none, else only what it names.
        (None, Some(headers)) => (
            headers.metadata,
            if copy.keeps_headers() {
                headers.cache_control
            } else {
                copy.cache_control.clone()
            },
        ),
        (None, None) => {
            let head = source
                .head_object(HeadReq {
                    key: copy.source_key.clone(),
                    ..Default::default()
                })
                .await
                .map_err(reading)?;
            // The metadata must be the bytes' own: a source replaced
            // between the two reads is not copied half old, half new.
            if head.etag != read.etag {
                return Err(reading(crate::backend::source_changed()));
            }
            let cache_control = if copy.keeps_headers() {
                head.cache_control
            } else {
                copy.cache_control.clone()
            };
            (head.metadata.unwrap_or_default(), cache_control)
        }
    };
    let written = target
        .put(BackendPutReq {
            key: copy.key.clone(),
            body: read.body,
            content_type: copy.content_type.clone().unwrap_or(read.content_type),
            cache_control,
            metadata,
            if_none_match: copy.if_none_match,
        })
        .await
        .map_err(|error| CopyFailure {
            error,
            provider: target.provider(),
            from_source: false,
        })?;
    Ok((written, read.etag))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::backend::mock::{MockBackend, MockCall};
    use crate::backend::{GetResp, HeadResp};
    use chrono::Utc;
    use serde_json::json;
    use std::sync::Arc;

    fn object(body: &[u8]) -> GetResp {
        GetResp {
            body: body.to_vec(),
            content_type: "application/gzip".into(),
            etag: "\"src\"".into(),
            last_modified: Utc::now(),
            size: body.len() as u64,
            offset: 0,
            headers: None,
        }
    }

    fn head(metadata: Option<HashMap<String, String>>) -> HeadResp {
        HeadResp {
            metadata,
            checksum_sha256: None,
            checksum_type: None,
            content_type: "application/gzip".into(),
            cache_control: None,
            etag: "\"src\"".into(),
            last_modified: Utc::now(),
            size: 5,
        }
    }

    /// Two mock buckets: mocks never copy server-side, so every copy here
    /// goes through the worker.
    fn state() -> (AppState, Arc<MockBackend>, Arc<MockBackend>) {
        let source = Arc::new(MockBackend::default());
        let target = Arc::new(MockBackend::default());
        let backends = HashMap::from([
            ("staging".to_string(), source.clone() as Arc<dyn Backend>),
            ("cdn".to_string(), target.clone() as Arc<dyn Backend>),
        ]);
        (AppState::new(backends), source, target)
    }

    fn req(v: serde_json::Value) -> CopyReq {
        serde_json::from_value(v).unwrap()
    }

    #[tokio::test]
    async fn a_pair_without_a_server_copy_goes_through_the_worker() {
        let (st, source, target) = state();
        source.responses.lock().unwrap().get = Some(Ok(object(b"hello")));
        source.responses.lock().unwrap().head = Some(Ok(head(Some(HashMap::from([(
            "sha256".to_string(),
            "abc".to_string(),
        )])))));
        let resp = handle_copy(
            &st,
            req(json!({
                "source_bucket": "staging", "source_key": "staging/1/a.dmg",
                "bucket": "cdn", "key": "workers/a/1/a.dmg",
                "cache_control": "public, max-age=31536000, immutable"
            })),
        )
        .await
        .unwrap();
        assert!(!resp.server_side);
        let calls = target.calls.lock().unwrap();
        match &calls[..] {
            [MockCall::Put(put)] => {
                assert_eq!(put.key, "workers/a/1/a.dmg");
                assert_eq!(put.body, b"hello");
                assert_eq!(put.content_type, "application/gzip");
                assert_eq!(
                    put.cache_control.as_deref(),
                    Some("public, max-age=31536000, immutable")
                );
                assert_eq!(put.metadata.get("sha256").map(String::as_str), Some("abc"));
            }
            other => panic!("expected one put, got {other:?}"),
        }
        match &source.calls.lock().unwrap()[0] {
            MockCall::Get(get) => assert_eq!(get.max_inline_bytes, Some(COPY_THROUGH_WORKER_CAP)),
            other => panic!("expected a capped get, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn headers_that_came_with_the_bytes_are_not_asked_for_again() {
        let (st, source, target) = state();
        let mut read = object(b"hello");
        read.headers = Some(crate::backend::ObjectHeaders {
            cache_control: Some("private".into()),
            metadata: HashMap::from([("sha256".to_string(), "abc".to_string())]),
        });
        source.responses.lock().unwrap().get = Some(Ok(read));
        // Written since, with the same bytes and so, on S3, the same ETag.
        let mut later = head(None);
        later.cache_control = Some("public".into());
        source.responses.lock().unwrap().head = Some(Ok(later));
        handle_copy(
            &st,
            req(json!({ "source_bucket": "staging", "source_key": "a",
                        "bucket": "cdn", "key": "a" })),
        )
        .await
        .unwrap();
        let calls = target.calls.lock().unwrap();
        let [MockCall::Put(put)] = &calls[..] else {
            panic!("expected one put, got {calls:?}");
        };
        assert_eq!(put.cache_control.as_deref(), Some("private"));
        assert_eq!(put.metadata["sha256"], "abc");
        let calls = source.calls.lock().unwrap();
        assert!(matches!(&calls[..], [MockCall::Get(_)]), "{calls:?}");
    }

    /// A stub engine for a worker bucket: answers nothing, records calls.
    #[derive(Default)]
    struct Silent(std::sync::Mutex<Vec<String>>);

    #[async_trait::async_trait]
    impl crate::backend::worker::FunctionCaller for Silent {
        async fn call_function(
            &self,
            function_id: &str,
            _payload: serde_json::Value,
            _timeout_ms: u64,
        ) -> Result<serde_json::Value, iii_sdk::Error> {
            self.0.lock().unwrap().push(function_id.to_string());
            Ok(json!({}))
        }
    }

    #[tokio::test]
    async fn a_copy_into_a_worker_bucket_reads_no_more_than_one_call_carries() {
        let source = Arc::new(MockBackend::default());
        let engine = Arc::new(Silent::default());
        let target = crate::backend::worker::WorkerBackend::new(
            engine.clone(),
            "drive".into(),
            "files".into(),
            None,
        );
        let st = AppState::new(HashMap::from([
            ("staging".to_string(), source.clone() as Arc<dyn Backend>),
            ("drive".to_string(), Arc::new(target) as Arc<dyn Backend>),
        ]));
        // An object one byte past what a call to the worker carries.
        let mut big = object(b"x");
        big.size = crate::handlers::INLINE_BODY_CAP + 1;
        source.responses.lock().unwrap().get = Some(Ok(big));
        let err = handle_copy(
            &st,
            req(json!({ "source_bucket": "staging", "source_key": "a",
                        "bucket": "drive", "key": "a" })),
        )
        .await
        .unwrap_err();
        assert!(err.contains("OBJECT_TOO_LARGE"), "{err}");
        match &source.calls.lock().unwrap()[0] {
            MockCall::Get(get) => {
                assert_eq!(get.max_inline_bytes, Some(crate::handlers::INLINE_BODY_CAP))
            }
            other => panic!("expected a capped get, got {other:?}"),
        }
        // Refused before anything reached the worker.
        assert!(engine.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_stated_content_type_and_metadata_replace_the_sources() {
        let (st, source, target) = state();
        source.responses.lock().unwrap().get = Some(Ok(object(b"hello")));
        handle_copy(
            &st,
            req(json!({
                "source_bucket": "staging", "source_key": "a",
                "bucket": "cdn", "key": "b",
                "content_type": "application/x-apple-diskimage",
                "metadata": {}
            })),
        )
        .await
        .unwrap();
        // With the metadata stated, the source's is never read.
        assert!(
            !source
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|call| matches!(call, MockCall::Head(_)))
        );
        match &target.calls.lock().unwrap()[0] {
            MockCall::Put(put) => {
                assert_eq!(put.content_type, "application/x-apple-diskimage");
                assert!(put.metadata.is_empty());
            }
            other => panic!("expected a put, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn too_large_to_go_through_the_worker_is_refused_before_writing() {
        let (st, source, target) = state();
        let mut big = object(b"x");
        big.size = COPY_THROUGH_WORKER_CAP + 1;
        source.responses.lock().unwrap().get = Some(Ok(big));
        let err = handle_copy(
            &st,
            req(
                json!({"source_bucket": "staging", "source_key": "a", "bucket": "cdn", "key": "b"}),
            ),
        )
        .await
        .unwrap_err();
        assert!(err.contains("OBJECT_TOO_LARGE"), "{err}");
        assert!(target.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_missing_source_names_the_source() {
        let (st, _source, _target) = state();
        let err = handle_copy(
            &st,
            req(json!({"source_bucket": "staging", "source_key": "gone", "bucket": "cdn", "key": "b"})),
        )
        .await
        .unwrap_err();
        assert!(err.contains("OBJECT_NOT_FOUND"), "{err}");
        assert!(err.contains("staging") && err.contains("gone"), "{err}");
    }

    #[tokio::test]
    async fn bad_requests_never_reach_a_backend() {
        for (body, code) in [
            (
                json!({"source_bucket": "staging", "source_key": "a", "bucket": "staging", "key": "a"}),
                "CONFIG_ERROR",
            ),
            (
                json!({"source_bucket": "staging", "source_key": "../x", "bucket": "cdn", "key": "b"}),
                "INVALID_KEY",
            ),
            (
                json!({"source_bucket": "staging", "source_key": "a", "bucket": "cdn", "key": "%2e%2e/x"}),
                "INVALID_KEY",
            ),
            (
                json!({"source_bucket": "nope", "source_key": "a", "bucket": "cdn", "key": "b"}),
                "UNKNOWN_BUCKET",
            ),
        ] {
            let (st, source, target) = state();
            let err = handle_copy(&st, req(body.clone())).await.unwrap_err();
            assert!(err.contains(code), "{body}: {err}");
            assert!(source.calls.lock().unwrap().is_empty(), "{body}");
            assert!(target.calls.lock().unwrap().is_empty(), "{body}");
        }
    }
}
