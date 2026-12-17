//! `storage::moveObject` — rename an object inside one bucket.
//!
//! The provider moves it itself where it can, whatever the size: a local
//! bucket renames (a hard link, no byte copied), S3 and R2 copy with
//! `CopyObject` pinned to the source's ETag, GCS copies pinned to the
//! source's generation. The source is then removed only while it is still
//! the version that was copied. Otherwise the object goes through the worker
//! (read, write, delete), up to [`COPY_THROUGH_WORKER_CAP`].
//!
//! [`COPY_THROUGH_WORKER_CAP`]: super::copy_object::COPY_THROUGH_WORKER_CAP

use super::copy_object::copy_through_worker;
use super::{AppState, IfNoneMatch, ensure_absent, err_to_str, validate_key};
use crate::backend::{
    Backend, BackendError, CopyReq as BackendCopyReq, DeleteReq, HeadReq, MoveReq as BackendMoveReq,
};
use crate::error::{StorageError, backend_error_to_storage};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
/// Move `source_key` to `key` in `bucket`, keeping the object's content
/// type, metadata and bytes.
pub struct MoveReq {
    pub bucket: String,
    pub source_key: String,
    pub key: String,
    /// `"*"`: move only when `key` holds no object (`OBJECT_EXISTS`
    /// otherwise; nothing is written and the source stays).
    #[serde(default)]
    pub if_none_match: Option<IfNoneMatch>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct MoveResp {
    pub etag: String,
    pub size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_id: Option<String>,
    /// True when the provider moved the object itself; false when the bytes
    /// went through the worker.
    pub server_side: bool,
    /// False only when the source was replaced while it moved: `key` holds
    /// the version that was moved and `source_key` keeps the newer one.
    pub source_deleted: bool,
}

pub async fn handle(state: &AppState, req: MoveReq) -> Result<MoveResp, String> {
    validate_key(&req.source_key).map_err(err_to_str)?;
    validate_key(&req.key).map_err(err_to_str)?;
    if req.source_key == req.key {
        return Err(err_to_str(StorageError::ConfigError {
            message: "the source and the destination are the same object".into(),
        }));
    }
    let backend = state.writable(&req.bucket).await.map_err(err_to_str)?;
    // A missing object is the source; any other failure is reported against
    // the destination, where the write happens.
    let fail = |error: BackendError, provider: &str| {
        let key = match error {
            BackendError::NotFound => &req.source_key,
            _ => &req.key,
        };
        err_to_str(backend_error_to_storage(error, provider, &req.bucket, key))
    };
    let if_none_match = req.if_none_match.is_some();
    if if_none_match {
        ensure_absent(backend.as_ref(), &req.bucket, &req.key)
            .await
            .map_err(err_to_str)?;
    }
    let moved = backend
        .move_object(&BackendMoveReq {
            source_key: req.source_key.clone(),
            key: req.key.clone(),
            if_none_match,
        })
        .await
        .map_err(|error| fail(error, backend.provider()))?;
    if let Some(done) = moved {
        return Ok(MoveResp {
            etag: done.etag,
            size: done.size,
            version_id: done.version_id,
            server_side: true,
            source_deleted: done.source_deleted,
        });
    }

    let copy = BackendCopyReq {
        source_key: req.source_key.clone(),
        key: req.key.clone(),
        if_none_match,
        ..Default::default()
    };
    let (written, source_etag) = copy_through_worker(backend.as_ref(), backend.as_ref(), &copy)
        .await
        .map_err(|(error, provider)| fail(error, provider))?;
    let source_deleted = delete_if_unchanged(backend.as_ref(), &req.source_key, &source_etag)
        .await
        .map_err(|error| {
            err_to_str(backend_error_to_storage(
                error,
                backend.provider(),
                &req.bucket,
                &req.source_key,
            ))
        })?;
    Ok(MoveResp {
        etag: written.etag,
        size: written.size,
        version_id: written.version_id,
        server_side: false,
        source_deleted,
    })
}

/// Delete `key` only while its ETag is still `etag` (checked with a HEAD
/// just before): false when it changed, true when it is gone.
async fn delete_if_unchanged(
    backend: &dyn Backend,
    key: &str,
    etag: &str,
) -> Result<bool, BackendError> {
    match backend
        .head(HeadReq {
            key: key.to_string(),
            ..Default::default()
        })
        .await
    {
        Ok(current) if current.etag != etag => return Ok(false),
        Ok(_) => {}
        Err(BackendError::NotFound) => return Ok(true),
        Err(error) => return Err(error),
    }
    backend
        .delete(DeleteReq {
            key: key.to_string(),
            version_id: None,
        })
        .await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::mock::{MockBackend, MockCall};
    use crate::backend::{GetResp, HeadResp};
    use chrono::Utc;
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::Arc;

    fn state() -> (AppState, Arc<MockBackend>) {
        let mock = Arc::new(MockBackend::default());
        let backends = HashMap::from([("files".to_string(), mock.clone() as Arc<dyn Backend>)]);
        (AppState::new(backends), mock)
    }

    fn req(v: serde_json::Value) -> MoveReq {
        serde_json::from_value(v).unwrap()
    }

    fn head(etag: &str) -> HeadResp {
        HeadResp {
            metadata: None,
            checksum_sha256: None,
            checksum_type: None,
            content_type: "text/plain".into(),
            etag: etag.into(),
            last_modified: Utc::now(),
            size: 3,
        }
    }

    #[tokio::test]
    async fn without_a_server_move_it_copies_then_deletes_the_version_it_read() {
        let (state, mock) = state();
        {
            let mut responses = mock.responses.lock().unwrap();
            responses.get = Some(Ok(GetResp {
                body: b"abc".to_vec(),
                content_type: "text/plain".into(),
                etag: "\"v1\"".into(),
                last_modified: Utc::now(),
                size: 3,
                offset: 0,
            }));
            responses.head = Some(Ok(head("\"v1\"")));
        }
        let moved = handle(
            &state,
            req(json!({"bucket": "files", "source_key": "a.txt", "key": "b.txt"})),
        )
        .await
        .unwrap();
        assert!(!moved.server_side);
        assert!(moved.source_deleted);
        let calls = mock.calls.lock().unwrap();
        let put = calls
            .iter()
            .find_map(|call| match call {
                MockCall::Put(put) => Some(put.clone()),
                _ => None,
            })
            .expect("a write");
        assert_eq!(put.key, "b.txt");
        assert_eq!(put.body, b"abc");
        assert!(!put.if_none_match);
        assert!(matches!(calls.last(), Some(MockCall::Delete(d)) if d.key == "a.txt"));
    }

    #[tokio::test]
    async fn a_source_replaced_during_the_move_is_kept() {
        let (state, mock) = state();
        {
            let mut responses = mock.responses.lock().unwrap();
            responses.get = Some(Ok(GetResp {
                body: b"abc".to_vec(),
                content_type: "text/plain".into(),
                etag: "\"v1\"".into(),
                last_modified: Utc::now(),
                size: 3,
                offset: 0,
            }));
            responses.head = Some(Ok(head("\"v2\"")));
        }
        let moved = handle(
            &state,
            req(json!({"bucket": "files", "source_key": "a.txt", "key": "b.txt"})),
        )
        .await
        .unwrap();
        assert!(!moved.source_deleted);
        assert!(
            !mock
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|call| matches!(call, MockCall::Delete(_)))
        );
    }

    #[tokio::test]
    async fn a_taken_destination_is_refused_before_anything_moves() {
        let (state, mock) = state();
        mock.responses.lock().unwrap().head = Some(Ok(head("\"there\"")));
        let error = handle(
            &state,
            req(json!({"bucket": "files", "source_key": "a.txt", "key": "b.txt", "if_none_match": "*"})),
        )
        .await
        .unwrap_err();
        assert!(error.contains("OBJECT_EXISTS"), "{error}");
        assert!(error.contains("b.txt"), "{error}");
        let calls = mock.calls.lock().unwrap();
        assert!(
            calls
                .iter()
                .all(|call| matches!(call, MockCall::Head(h) if h.key == "b.txt")),
            "{calls:?}"
        );
    }

    #[tokio::test]
    async fn bad_requests_never_reach_the_backend() {
        let (state, mock) = state();
        for payload in [
            json!({"bucket": "files", "source_key": "a", "key": "a"}),
            json!({"bucket": "files", "source_key": "../a", "key": "b"}),
            json!({"bucket": "files", "source_key": "a", "key": "x/../b"}),
        ] {
            assert!(handle(&state, req(payload)).await.is_err());
        }
        assert!(
            serde_json::from_value::<MoveReq>(
                json!({"bucket": "files", "source_key": "a", "key": "b", "if_none_match": "etag"})
            )
            .is_err()
        );
        assert!(mock.calls.lock().unwrap().is_empty());
    }
}
