//! `storage::presignUrl` — short-lived URL for browser direct upload/download.

use super::{AppState, IfNoneMatch, err_to_str, validate_key};
use crate::backend::{PresignMethod, PresignReq as BackendPresignReq};
use crate::error::{StorageError, backend_error_to_storage};
use crate::fx::{Gcs, LocalObjects, OnObjectCreated, R2, S3};
use chrono::{DateTime, Utc};
use iii_sdk::fx::{Call, Delete, Fx, Get, Post, Read, Write};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const MIN_EXPIRY: u64 = 30;
const MAX_EXPIRY: u64 = 86400;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PresignReq {
    pub bucket: String,
    pub key: String,
    pub method: HttpMethod,
    pub content_type: Option<String>,
    #[serde(default = "default_expires")]
    pub expires_in_seconds: u64,
    /// GET-only: override `Content-Disposition` header on the served response.
    /// Rejected with `INVALID_PRESIGN_PARAMS` if set on a PUT presign.
    pub response_content_disposition: Option<String>,
    /// GET-only: override `Content-Type` header on the served response.
    /// Rejected with `INVALID_PRESIGN_PARAMS` if set on a PUT presign.
    pub response_content_type: Option<String>,
    /// PUT-only, `"*"`: the upload succeeds only when the key holds no
    /// object (HTTP 412 otherwise, nothing written). The answer's `headers`
    /// carry the header the provider checks; send them all.
    #[serde(default)]
    pub if_none_match: Option<IfNoneMatch>,
}

#[derive(Debug, Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    Get,
    Put,
}

fn default_expires() -> u64 {
    600
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PresignResp {
    pub url: String,
    pub expires_at: DateTime<Utc>,
    /// PUT: the headers the upload must send exactly as given (they are
    /// signed into the URL): `Content-Type`, and with `if_none_match` the
    /// provider's create-only header. Absent for GET.
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub headers: HashMap<String, String>,
}

pub async fn handle_presign_url(state: &AppState, req: PresignReq) -> Result<PresignResp, String> {
    validate_key(&req.key).map_err(err_to_str)?;
    if req.expires_in_seconds < MIN_EXPIRY || req.expires_in_seconds > MAX_EXPIRY {
        return Err(err_to_str(StorageError::InvalidPresignParams {
            reason: format!(
                "expires_in_seconds must be in [{MIN_EXPIRY},{MAX_EXPIRY}]; got {}",
                req.expires_in_seconds
            ),
        }));
    }
    let method = match req.method {
        HttpMethod::Get => PresignMethod::Get,
        HttpMethod::Put => PresignMethod::Put,
    };
    if matches!(method, PresignMethod::Put) && req.content_type.is_none() {
        return Err(err_to_str(StorageError::InvalidPresignParams {
            reason: "content_type is required for PUT presigns to prevent type smuggling".into(),
        }));
    }
    if matches!(method, PresignMethod::Get) && req.if_none_match.is_some() {
        return Err(err_to_str(StorageError::InvalidPresignParams {
            reason: "if_none_match is only valid for PUT presigns".into(),
        }));
    }
    if matches!(method, PresignMethod::Put)
        && (req.response_content_disposition.is_some() || req.response_content_type.is_some())
    {
        return Err(err_to_str(StorageError::InvalidPresignParams {
            reason: "response_content_disposition and response_content_type are only valid for GET presigns".into(),
        }));
    }
    for (field, value) in [
        (
            "response_content_disposition",
            req.response_content_disposition.as_deref(),
        ),
        (
            "response_content_type",
            req.response_content_type.as_deref(),
        ),
    ] {
        if value.is_some_and(|v| v.chars().any(char::is_control)) {
            return Err(err_to_str(StorageError::InvalidPresignParams {
                reason: format!("{field} must not contain control characters (CR, LF, …)"),
            }));
        }
    }
    let backend = match method {
        PresignMethod::Put => state.writable(&req.bucket).await,
        PresignMethod::Get => state.backend(&req.bucket).await,
    }
    .map_err(err_to_str)?;
    let resp = backend
        .presign(BackendPresignReq {
            key: req.key.clone(),
            method,
            if_none_match: req.if_none_match.is_some(),
            content_type: req.content_type,
            expires_in_seconds: req.expires_in_seconds,
            response_content_disposition: req.response_content_disposition,
            response_content_type: req.response_content_type,
        })
        // What the URL lets its holder do, later and out of this call: read
        // the object, or write it. A function that can sign a write is a write.
        .fx::<Read<LocalObjects>>()
        .fx::<Get<S3>>()
        .fx::<Get<R2>>()
        .fx::<Get<Gcs>>()
        .fx::<Write<LocalObjects>>()
        .fx::<Delete<LocalObjects>>()
        .fx::<Post<S3>>()
        .fx::<Post<R2>>()
        .fx::<Post<Gcs>>()
        .fx::<Call<OnObjectCreated>>()
        .await
        .map_err(|e| {
            err_to_str(backend_error_to_storage(
                e,
                backend.provider(),
                &req.bucket,
                &req.key,
            ))
        })?;
    Ok(PresignResp {
        url: resp.url,
        expires_at: resp.expires_at,
        headers: resp.headers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::backend::mock::MockBackend;
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::Arc;

    fn state() -> AppState {
        let m = Arc::new(MockBackend::default());
        let mut map = HashMap::new();
        map.insert("uploads".to_string(), m as Arc<dyn Backend>);
        AppState::new(map)
    }

    fn req(v: serde_json::Value) -> PresignReq {
        serde_json::from_value(v).unwrap()
    }

    #[tokio::test]
    async fn header_overrides_with_control_characters_are_refused() {
        for field in ["response_content_disposition", "response_content_type"] {
            let mut payload = json!({"bucket":"uploads","key":"k","method":"GET"});
            payload[field] = json!("attachment\r\nSet-Cookie: x=1");
            let err = handle_presign_url(&state(), req(payload))
                .await
                .unwrap_err();
            assert!(
                err.contains("INVALID_PRESIGN_PARAMS") && err.contains(field),
                "{err}"
            );
        }
        let ok = json!({"bucket":"uploads","key":"k","method":"GET",
                        "response_content_disposition":"attachment; filename=\"a b.mp4\""});
        handle_presign_url(&state(), req(ok)).await.unwrap();
    }

    #[tokio::test]
    async fn presign_get_succeeds() {
        let st = state();
        let r = super::handle_presign_url(
            &st,
            req(json!({
                "bucket":"uploads","key":"k","method":"GET","expires_in_seconds":600
            })),
        )
        .await
        .unwrap();
        assert!(r.url.starts_with("https://"));
    }

    #[tokio::test]
    async fn presign_put_requires_content_type() {
        let st = state();
        let err = super::handle_presign_url(
            &st,
            req(json!({
                "bucket":"uploads","key":"k","method":"PUT","expires_in_seconds":600
            })),
        )
        .await
        .unwrap_err();
        assert!(err.contains("INVALID_PRESIGN_PARAMS"), "got: {err}");
        assert!(err.contains("content_type"), "got: {err}");
    }

    #[tokio::test]
    async fn presign_expiry_below_30_errors() {
        let st = state();
        let err = super::handle_presign_url(
            &st,
            req(json!({
                "bucket":"uploads","key":"k","method":"GET","expires_in_seconds":10
            })),
        )
        .await
        .unwrap_err();
        assert!(err.contains("INVALID_PRESIGN_PARAMS"), "got: {err}");
    }

    #[tokio::test]
    async fn presign_expiry_above_86400_errors() {
        let st = state();
        let err = super::handle_presign_url(
            &st,
            req(json!({
                "bucket":"uploads","key":"k","method":"GET","expires_in_seconds":100000
            })),
        )
        .await
        .unwrap_err();
        assert!(err.contains("INVALID_PRESIGN_PARAMS"), "got: {err}");
    }

    fn state_with_mock() -> (AppState, Arc<MockBackend>) {
        let m = Arc::new(MockBackend::default());
        let mut map = HashMap::new();
        map.insert("uploads".to_string(), Arc::clone(&m) as Arc<dyn Backend>);
        let st = AppState::new(map);
        (st, m)
    }

    #[tokio::test]
    async fn presign_get_threads_response_overrides_to_backend() {
        let (st, mock) = state_with_mock();
        super::handle_presign_url(
            &st,
            req(json!({
                "bucket": "uploads",
                "key": "file.pdf",
                "method": "GET",
                "expires_in_seconds": 600,
                "response_content_disposition": "attachment; filename=\"file.pdf\"",
                "response_content_type": "application/pdf"
            })),
        )
        .await
        .unwrap();

        let calls = mock.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        if let crate::backend::mock::MockCall::Presign(presign_req) = &calls[0] {
            assert_eq!(
                presign_req.response_content_disposition.as_deref(),
                Some("attachment; filename=\"file.pdf\"")
            );
            assert_eq!(
                presign_req.response_content_type.as_deref(),
                Some("application/pdf")
            );
        } else {
            panic!("expected Presign call, got: {:?}", calls[0]);
        }
    }

    #[tokio::test]
    async fn presign_put_with_response_override_is_rejected() {
        let st = state();
        let err = super::handle_presign_url(
            &st,
            req(json!({
                "bucket": "uploads",
                "key": "k",
                "method": "PUT",
                "content_type": "image/png",
                "expires_in_seconds": 600,
                "response_content_disposition": "attachment; filename=\"k\""
            })),
        )
        .await
        .unwrap_err();
        assert!(err.contains("INVALID_PRESIGN_PARAMS"), "got: {err}");
        assert!(
            err.contains("response_content_disposition") || err.contains("GET"),
            "got: {err}"
        );
    }
}
