//! `storage::putObject` — write an object to a configured bucket.

use super::{AppState, INLINE_BODY_CAP, IfNoneMatch, err_to_str, validate_key};
use crate::backend::PutReq as BackendPutReq;
use crate::error::{StorageError, backend_error_to_storage};
use crate::uri::object_uri;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Deserialize, JsonSchema)]
/// Write a genuinely small object inline. The complete base64 payload is
/// buffered, with a 10 MiB decoded hard limit. Use `storage::presignPost` or a
/// signed PUT from `storage::presignUrl` for files and larger objects.
pub struct PutReq {
    pub bucket: String,
    pub key: String,
    /// Base64-encoded small body (10 MiB decoded hard limit). The legacy field
    /// name `body` is accepted as an alias for backward compatibility.
    #[serde(alias = "body")]
    pub body_base64: String,
    pub content_type: Option<String>,
    pub cache_control: Option<String>,
    #[serde(default)]
    pub metadata: HashMap<String, String>,
    /// `"*"`: write only when the key holds no object (`OBJECT_EXISTS`
    /// otherwise, and nothing is written).
    #[serde(default)]
    pub if_none_match: Option<IfNoneMatch>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PutResp {
    pub etag: String,
    pub size: u64,
    pub version_id: Option<String>,
    /// `iii://storage/<bucket>/<key>`: show the person this, not a presigned
    /// URL. Absent for a key no reference can name (an empty, `.` or `..`
    /// segment, or a control character).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
}

pub async fn handle_put(state: &AppState, req: PutReq) -> Result<PutResp, String> {
    validate_key(&req.key).map_err(err_to_str)?;
    let backend = state.writable(&req.bucket).await.map_err(err_to_str)?;
    // Reject before allocating: the encoded length and its padding give
    // the decoded length (exact for valid base64, which is all the decoder
    // takes). If it exceeds the cap, refuse without ever allocating the
    // decode buffer.
    let max_decoded = super::decoded_len(&req.body_base64);
    if max_decoded > INLINE_BODY_CAP {
        return Err(err_to_str(StorageError::BodyTooLarge {
            size: max_decoded,
            cap: INLINE_BODY_CAP,
        }));
    }
    let bytes = B64.decode(&req.body_base64).map_err(|e| {
        err_to_str(StorageError::InvalidBase64 {
            reason: e.to_string(),
        })
    })?;
    // decoded_len is exact for anything the decoder takes, so this only
    // holds the invariant should the two ever disagree.
    if bytes.len() as u64 > INLINE_BODY_CAP {
        return Err(err_to_str(StorageError::BodyTooLarge {
            size: bytes.len() as u64,
            cap: INLINE_BODY_CAP,
        }));
    }
    let content_type = req
        .content_type
        .unwrap_or_else(|| "application/octet-stream".to_string());
    let resp = backend
        .put(BackendPutReq {
            key: req.key.clone(),
            body: bytes,
            content_type,
            cache_control: req.cache_control,
            metadata: req.metadata,
            if_none_match: req.if_none_match.is_some(),
        })
        .await
        .map_err(|e| match e {
            // A body the backend refuses for its size (a worker bucket's
            // service with a lower limit) is this function's own error.
            crate::backend::BackendError::ObjectTooLarge { actual_size, cap } => {
                err_to_str(StorageError::BodyTooLarge {
                    size: actual_size,
                    cap,
                })
            }
            e => err_to_str(backend_error_to_storage(
                e,
                backend.provider(),
                &req.bucket,
                &req.key,
            )),
        })?;
    Ok(PutResp {
        etag: resp.etag,
        size: resp.size,
        version_id: resp.version_id,
        uri: object_uri(&req.bucket, &req.key),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::mock::{MockBackend, MockCall};
    use crate::backend::{Backend, BackendError};
    use serde_json::json;
    use std::sync::Arc;

    /// Returns `(AppState, Arc<MockBackend>)` — keep the typed Arc for
    /// inspection alongside the trait-object stored in AppState.
    fn state() -> (AppState, Arc<MockBackend>) {
        let m = Arc::new(MockBackend::default());
        let mut map = HashMap::new();
        map.insert("uploads".to_string(), m.clone() as Arc<dyn Backend>);
        (AppState::new(map), m)
    }

    fn req(v: serde_json::Value) -> PutReq {
        serde_json::from_value(v).unwrap()
    }

    #[tokio::test]
    async fn happy_path_decodes_and_forwards() {
        let (st, mock) = state();
        let body = B64.encode(b"hello");
        let resp = super::handle_put(
            &st,
            req(json!({
                "bucket": "uploads",
                "key": "k",
                "body_base64": body,
                "content_type": "text/plain"
            })),
        )
        .await
        .unwrap();
        assert!(!resp.etag.is_empty());
        let calls = mock.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        match &calls[0] {
            MockCall::Put(p) => {
                assert_eq!(p.body, b"hello");
                assert_eq!(p.content_type, "text/plain");
            }
            other => panic!("expected Put, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn put_and_head_have_uri() {
        let (st, mock) = state();
        {
            let mut responses = mock.responses.lock().unwrap();
            responses.head = Some(Ok(crate::backend::HeadResp {
                metadata: None,
                checksum_sha256: None,
                checksum_type: None,
                content_type: "application/pdf".into(),
                cache_control: None,
                etag: "\"e\"".into(),
                last_modified: chrono::Utc::now(),
                size: 4,
            }));
            responses.get = Some(Ok(crate::backend::GetResp {
                body: b"%PDF".to_vec(),
                content_type: "application/pdf".into(),
                etag: "\"e\"".into(),
                last_modified: chrono::Utc::now(),
                size: 4,
                offset: 0,
                headers: None,
            }));
        }
        let put = super::handle_put(
            &st,
            req(json!({
                "bucket": "uploads",
                "key": "q4/summary.pdf",
                "body_base64": B64.encode(b"%PDF"),
            })),
        )
        .await
        .unwrap();
        assert_eq!(
            put.uri.as_deref(),
            Some("iii://storage/uploads/q4/summary.pdf")
        );
        let head = crate::handlers::head_object::handle_head(
            &st,
            serde_json::from_value(json!({"bucket": "uploads", "key": "q4/summary.pdf"})).unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(head.uri, put.uri);
        let get = crate::handlers::get_object::handle_get(
            &st,
            serde_json::from_value(json!({"bucket": "uploads", "key": "q4/summary.pdf"})).unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(get.uri, put.uri);
        assert_eq!(
            serde_json::to_value(&put).unwrap()["uri"],
            "iii://storage/uploads/q4/summary.pdf"
        );
    }

    #[tokio::test]
    async fn unknown_bucket_returns_unknown_bucket_error() {
        let (st, _mock) = state();
        let body = B64.encode(b"x");
        let err = super::handle_put(
            &st,
            req(json!({"bucket":"missing","key":"k","body_base64":body})),
        )
        .await
        .unwrap_err();
        assert!(err.contains("UNKNOWN_BUCKET"), "got: {err}");
    }

    #[tokio::test]
    async fn invalid_base64_errors() {
        let (st, _mock) = state();
        let err = super::handle_put(
            &st,
            req(json!({"bucket":"uploads","key":"k","body_base64":"@@@not_b64@@@"})),
        )
        .await
        .unwrap_err();
        assert!(err.contains("INVALID_BASE64"), "got: {err}");
    }

    #[tokio::test]
    async fn body_too_large_errors() {
        let (st, _mock) = state();
        let big = vec![0u8; (INLINE_BODY_CAP + 1) as usize];
        let body = B64.encode(&big);
        let err = super::handle_put(
            &st,
            req(json!({"bucket":"uploads","key":"k","body_base64":body})),
        )
        .await
        .unwrap_err();
        assert!(err.contains("BODY_TOO_LARGE"), "got: {err}");
    }

    #[tokio::test]
    async fn a_body_the_backend_refuses_for_its_size_is_body_too_large() {
        let (st, mock) = state();
        mock.responses.lock().unwrap().put = Some(Err(BackendError::ObjectTooLarge {
            actual_size: 6,
            cap: 4,
        }));
        let err = super::handle_put(
            &st,
            req(json!({"bucket":"uploads","key":"k","body_base64":B64.encode(b"abcdef")})),
        )
        .await
        .unwrap_err();
        let err: serde_json::Value = serde_json::from_str(&err).unwrap();
        assert_eq!(
            (
                err["code"].as_str(),
                err["size"].as_u64(),
                err["cap"].as_u64()
            ),
            (Some("BODY_TOO_LARGE"), Some(6), Some(4)),
            "{err}"
        );
    }

    #[tokio::test]
    async fn a_body_of_exactly_the_cap_is_accepted() {
        // 10 MiB is not a multiple of 3: its base64 ends in padding, and
        // `len * 3 / 4` alone counts two bytes more than it holds.
        let (st, _mock) = state();
        let body = B64.encode(vec![0u8; INLINE_BODY_CAP as usize]);
        assert!(body.ends_with('='));
        super::handle_put(
            &st,
            req(json!({"bucket":"uploads","key":"k","body_base64":body})),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn empty_key_errors() {
        let (st, _mock) = state();
        let body = B64.encode(b"x");
        let err = super::handle_put(
            &st,
            req(json!({"bucket":"uploads","key":"","body_base64":body})),
        )
        .await
        .unwrap_err();
        assert!(
            err.contains("CONFIG_ERROR") || err.contains("must not be empty"),
            "got: {err}"
        );
    }

    #[tokio::test]
    async fn missing_content_type_defaults() {
        let (st, mock) = state();
        let body = B64.encode(b"x");
        super::handle_put(
            &st,
            req(json!({"bucket":"uploads","key":"k","body_base64":body})),
        )
        .await
        .unwrap();
        let calls = mock.calls.lock().unwrap();
        match &calls[0] {
            MockCall::Put(p) => assert_eq!(p.content_type, "application/octet-stream"),
            _ => panic!(),
        }
    }
}
