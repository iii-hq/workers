//! `storage::moveObject` — rename an object inside one bucket.
//!
//! The provider moves it itself where it can: a local bucket renames (a hard
//! link, no byte copied), S3 and R2 copy server-side pinned to the source's
//! ETag, GCS pinned to the source's generation. The source is then removed
//! only while it is still the version that was copied; the answer says how
//! that was checked (`source_check`). Otherwise the object goes through the
//! worker (read, write, delete), up to [`COPY_THROUGH_WORKER_CAP`].
//!
//! [`COPY_THROUGH_WORKER_CAP`]: super::copy_object::COPY_THROUGH_WORKER_CAP

use super::copy_object::copy_through_worker;
use super::{AppState, IfNoneMatch, ensure_absent, err_to_str, error_parts, validate_key};
use crate::backend::{
    Backend, BackendError, CopyReq as BackendCopyReq, DeleteReq, HeadReq,
    MoveReq as BackendMoveReq, SourceCheck, SourceKept, SourceRemoval,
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
    /// True when the source is gone. False when it was left in place
    /// (`source_error` says why): `key` holds the version that was moved.
    pub source_deleted: bool,
    /// How the move kept from deleting a source replaced after the copy:
    /// `conditional` (atomic: the local store's lock, or a delete the
    /// provider refuses for another version) or `head` (a HEAD just before
    /// the delete; a write landing in between is deleted with it).
    pub source_check: SourceCheckName,
    /// Why the source is still there: `SOURCE_CHANGED`, or the code of
    /// the failed delete.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_error: Option<SourceError>,
}

#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SourceCheckName {
    Conditional,
    Head,
}

impl From<SourceCheck> for SourceCheckName {
    fn from(check: SourceCheck) -> Self {
        match check {
            SourceCheck::Conditional => Self::Conditional,
            SourceCheck::Head => Self::Head,
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SourceError {
    pub code: String,
    pub message: String,
}

pub async fn handle_move_object(state: &AppState, req: MoveReq) -> Result<MoveResp, String> {
    validate_key(&req.source_key).map_err(err_to_str)?;
    validate_key(&req.key).map_err(err_to_str)?;
    if req.source_key == req.key {
        return Err(err_to_str(StorageError::ConfigError {
            message: "the source and the destination are the same object".into(),
        }));
    }
    let backend = state.writable(&req.bucket).await.map_err(err_to_str)?;
    // A missing or replaced object is the source; any other failure is
    // reported against the destination, where the write happens.
    let fail = |error: BackendError, provider: &str| {
        let key = match error {
            BackendError::NotFound | BackendError::SourceChanged => &req.source_key,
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
        return Ok(answer(
            &req,
            backend.as_ref(),
            done.etag,
            done.size,
            done.version_id,
            true,
            done.source,
        ));
    }

    let copy = BackendCopyReq {
        source_key: req.source_key.clone(),
        key: req.key.clone(),
        if_none_match,
        ..Default::default()
    };
    let (written, source_etag) = copy_through_worker(backend.as_ref(), backend.as_ref(), &copy)
        .await
        .map_err(|failure| fail(failure.error, failure.provider))?;
    let source = remove_if_unchanged(backend.as_ref(), &req.source_key, &source_etag).await;
    Ok(answer(
        &req,
        backend.as_ref(),
        written.etag,
        written.size,
        written.version_id,
        false,
        source,
    ))
}

/// The answer of a move whose copy succeeded: whatever became of the
/// source, the call succeeds.
fn answer(
    req: &MoveReq,
    backend: &dyn Backend,
    etag: String,
    size: u64,
    version_id: Option<String>,
    server_side: bool,
    source: SourceRemoval,
) -> MoveResp {
    let source_error = match source.kept {
        None => None,
        Some(SourceKept::Changed) => Some(SourceError {
            code: "SOURCE_CHANGED".into(),
            message: "the source was replaced after it was copied; it was left in place".into(),
        }),
        Some(SourceKept::Failed(error)) => {
            let (code, message) = error_parts(backend_error_to_storage(
                error,
                backend.provider(),
                &req.bucket,
                &req.source_key,
            ));
            tracing::warn!(bucket = %req.bucket, %code, "moved an object but could not remove its source");
            Some(SourceError { code, message })
        }
    };
    MoveResp {
        etag,
        size,
        version_id,
        server_side,
        source_deleted: source.deleted,
        source_check: source.check.into(),
        source_error,
    }
}

/// Delete `key` only while its ETag is still `etag`, checked with a HEAD
/// just before an unconditional delete (a backend without its own move).
async fn remove_if_unchanged(backend: &dyn Backend, key: &str, etag: &str) -> SourceRemoval {
    match backend
        .head_object(HeadReq {
            key: key.to_string(),
            ..Default::default()
        })
        .await
    {
        Ok(current) if current.etag != etag => return SourceRemoval::changed(SourceCheck::Head),
        Ok(_) => {}
        Err(BackendError::NotFound) => return SourceRemoval::deleted(SourceCheck::Head),
        Err(error) => return SourceRemoval::failed(SourceCheck::Head, error),
    }
    match backend
        .delete(DeleteReq {
            key: key.to_string(),
            version_id: None,
        })
        .await
    {
        Ok(_) | Err(BackendError::NotFound) => SourceRemoval::deleted(SourceCheck::Head),
        Err(error) => SourceRemoval::failed(SourceCheck::Head, error),
    }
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
            cache_control: None,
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
                headers: None,
            }));
            responses.head = Some(Ok(HeadResp {
                cache_control: Some("no-store".into()),
                ..head("\"v1\"")
            }));
        }
        let moved = handle_move_object(
            &state,
            req(json!({"bucket": "files", "source_key": "a.txt", "key": "b.txt"})),
        )
        .await
        .unwrap();
        assert!(!moved.server_side);
        assert!(moved.source_deleted);
        assert!(matches!(moved.source_check, SourceCheckName::Head));
        assert!(moved.source_error.is_none());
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
        assert_eq!(put.cache_control.as_deref(), Some("no-store"));
        assert!(!put.if_none_match);
        assert!(matches!(calls.last(), Some(MockCall::Delete(d)) if d.key == "a.txt"));
    }

    #[tokio::test]
    async fn a_source_replaced_during_the_copy_moves_nothing() {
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
                headers: None,
            }));
            // Its metadata read finds another object already.
            responses.head = Some(Ok(head("\"v2\"")));
        }
        let error = handle_move_object(
            &state,
            req(json!({"bucket": "files", "source_key": "a.txt", "key": "b.txt"})),
        )
        .await
        .unwrap_err();
        let error: serde_json::Value = serde_json::from_str(&error).unwrap();
        assert_eq!(error["code"], "SOURCE_CHANGED", "{error}");
        assert_eq!(error["bucket"], "files");
        assert_eq!(error["key"], "a.txt", "the source");
        assert!(
            !mock
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|call| matches!(call, MockCall::Put(_) | MockCall::Delete(_)))
        );
    }

    #[tokio::test]
    async fn a_source_replaced_after_the_copy_is_kept() {
        let (_state, mock) = state();
        mock.responses.lock().unwrap().head = Some(Ok(head("\"v2\"")));
        let source = remove_if_unchanged(mock.as_ref(), "a.txt", "\"v1\"").await;
        assert!(!source.deleted);
        let answered = answer(
            &req(json!({"bucket": "files", "source_key": "a.txt", "key": "b.txt"})),
            mock.as_ref(),
            "\"e\"".into(),
            3,
            None,
            false,
            source,
        );
        assert!(!answered.source_deleted);
        assert_eq!(answered.source_error.unwrap().code, "SOURCE_CHANGED");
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
    async fn a_failed_source_delete_still_answers_the_move() {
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
                headers: None,
            }));
            responses.head = Some(Ok(head("\"v1\"")));
            responses.delete = Some(Err(BackendError::AuthFailed("no delete".into())));
        }
        let moved = handle_move_object(
            &state,
            req(json!({"bucket": "files", "source_key": "a.txt", "key": "b.txt"})),
        )
        .await
        .expect("the copy happened: the move answers");
        assert!(!moved.source_deleted);
        let error = moved.source_error.expect("why the source stays");
        assert_eq!(error.code, "PROVIDER_AUTH_FAILED");
    }

    #[tokio::test]
    async fn a_taken_destination_is_refused_before_anything_moves() {
        let (state, mock) = state();
        mock.responses.lock().unwrap().head = Some(Ok(head("\"there\"")));
        let error = handle_move_object(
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
            assert!(handle_move_object(&state, req(payload)).await.is_err());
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
