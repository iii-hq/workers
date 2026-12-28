//! Discriminated, stable error codes returned to the engine. Mirrors
//! `database/src/error.rs`. The `code` field is the contract; the rest
//! is diagnostic.

use crate::backend::BackendError;
use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error, Serialize)]
#[serde(tag = "code")]
pub enum StorageError {
    #[serde(rename = "CONFIG_ERROR")]
    #[error("config error: {message}")]
    ConfigError { message: String },

    #[serde(rename = "UNKNOWN_BUCKET")]
    #[error("unknown bucket {bucket}")]
    UnknownBucket { bucket: String },

    /// The bucket is configured but its backend could not be built (an
    /// unresolvable reference, a bad field, rejected credentials), or what
    /// serves it cannot be reached (no worker serves a worker bucket).
    /// `stage` is `config` | `secrets` | `auth` | `endpoint`.
    #[serde(rename = "BUCKET_UNAVAILABLE")]
    #[error("bucket {bucket} is unavailable ({stage}): {message}")]
    BucketUnavailable {
        bucket: String,
        stage: String,
        message: String,
    },

    /// A ranged read starting past the end of the object.
    #[serde(rename = "INVALID_RANGE")]
    #[error("offset {offset} is past the end of the object ({size} bytes)")]
    InvalidRange { offset: u64, size: u64 },

    #[serde(rename = "OBJECT_NOT_FOUND")]
    #[error("object not found: {bucket}/{key}")]
    ObjectNotFound { bucket: String, key: String },

    #[serde(rename = "BODY_TOO_LARGE")]
    #[error(
        "body exceeds 10 MiB cap; use presignPost or a presignUrl PUT endpoint for file uploads"
    )]
    BodyTooLarge { size: u64, cap: u64 },

    #[serde(rename = "OBJECT_TOO_LARGE")]
    #[error(
        "object exceeds 10 MiB cap; use a signed GET endpoint from presignUrl for file downloads"
    )]
    ObjectTooLarge { size: u64, cap: u64 },

    #[serde(rename = "INVALID_KEY")]
    #[error("invalid key: {reason}")]
    InvalidKey { reason: String },

    #[serde(rename = "INVALID_BASE64")]
    #[error("invalid base64 payload: {reason}")]
    InvalidBase64 { reason: String },

    #[serde(rename = "INVALID_PRESIGN_PARAMS")]
    #[error("invalid presign params: {reason}")]
    InvalidPresignParams { reason: String },

    #[serde(rename = "PRESIGN_UNSUPPORTED")]
    #[error("presign unsupported on this backend: {reason}")]
    PresignUnsupported { reason: String },

    #[serde(rename = "PROVIDER_ERROR")]
    #[error("provider {provider} error: {message}")]
    ProviderError {
        provider: String,
        #[serde(rename = "inner_code")]
        inner_code: Option<String>,
        message: String,
    },

    #[serde(rename = "PROVIDER_AUTH_FAILED")]
    #[error("provider {provider} auth failed: {message}")]
    ProviderAuthFailed { provider: String, message: String },

    #[serde(rename = "CF_QUEUE_AUTH_FAILED")]
    #[error("cloudflare queue auth failed: {message}")]
    CfQueueAuthFailed { message: String },

    /// A write with `if_none_match: "*"` found the key taken: nothing was
    /// written (W1).
    #[serde(rename = "OBJECT_EXISTS")]
    #[error("object already exists: {bucket}/{key}")]
    ObjectExists { bucket: String, key: String },

    /// The bucket is configured `read_only: true`: every write is refused
    /// before it reaches the provider (W5).
    #[serde(rename = "BUCKET_READ_ONLY")]
    #[error("bucket {bucket} is read-only")]
    BucketReadOnly { bucket: String },

    /// No relay upload session has this id: it never existed, was aborted,
    /// failed, or expired with no byte received for its idle limit (W2).
    #[serde(rename = "UPLOAD_NOT_FOUND")]
    #[error("no upload session {upload_id}")]
    UploadNotFound { upload_id: String },

    /// A relay upload chunk that does not start where the session ends:
    /// resend from `received` (W2).
    #[serde(rename = "UPLOAD_OFFSET_MISMATCH")]
    #[error("upload {upload_id}: a chunk at {offset}, the session holds {received} bytes")]
    UploadOffsetMismatch {
        upload_id: String,
        offset: u64,
        received: u64,
    },

    /// `storage::uploadFinish` before the session holds the size
    /// `storage::uploadStart` declared (W2). The session stays open.
    #[serde(rename = "UPLOAD_INCOMPLETE")]
    #[error("upload {upload_id} holds {received} of {size} bytes")]
    UploadIncomplete {
        upload_id: String,
        received: u64,
        size: u64,
    },

    /// The bytes a relay upload received do not have the SHA-256 the
    /// client stated; nothing was written and the session is gone (W2).
    #[serde(rename = "CHECKSUM_MISMATCH")]
    #[error("upload {upload_id}: the received bytes have another SHA-256")]
    ChecksumMismatch {
        upload_id: String,
        /// The stated SHA-256, base64.
        expected: String,
        /// The SHA-256 of the bytes received, base64.
        actual: String,
    },

    /// The worker already holds its maximum of open relay upload sessions
    /// (W2): finish or abort one, or retry after `retry_after_seconds`, when
    /// the first idle one can expire.
    #[serde(rename = "TOO_MANY_UPLOADS")]
    #[error("too many open upload sessions (at most {limit}); retry in {retry_after_seconds} s")]
    TooManyUploads {
        limit: usize,
        retry_after_seconds: u64,
    },

    /// The relay sessions' buffers would exceed the worker's memory budget
    /// (W2): retry after `retry_after_seconds`.
    #[serde(rename = "UPLOAD_BUSY")]
    #[error(
        "relay uploads hold their memory budget ({budget_bytes} bytes, {needed_bytes} more needed); retry in {retry_after_seconds} s"
    )]
    UploadBusy {
        budget_bytes: u64,
        needed_bytes: u64,
        retry_after_seconds: u64,
    },

    /// A copy or move's source (`bucket`, `key`) was replaced while it was
    /// being copied: nothing was written. Retry to copy the new object.
    #[serde(rename = "SOURCE_CHANGED")]
    #[error("the source {bucket}/{key} changed during the copy; retry")]
    SourceChanged { bucket: String, key: String },

    /// A relay upload session ended by the worker: its bucket was removed or
    /// its configuration changed. Start a new one (W2).
    #[serde(rename = "UPLOAD_ABORTED")]
    #[error("upload {upload_id} was aborted: {reason}")]
    UploadAborted { upload_id: String, reason: String },
}

impl StorageError {
    /// Convert into the JSON string body that handlers return as their `Err`.
    /// Mirrors `database`'s `err_to_str`.
    pub fn to_wire_string(&self) -> String {
        serde_json::to_string(self).expect("every field is a text or a number")
    }
}

/// Map a `BackendError` (provider-agnostic) into a `StorageError` (wire-stable).
/// The `provider` and `bucket`/`key` come from the call site since `BackendError`
/// alone doesn't know which provider was invoked.
pub fn backend_error_to_storage(
    err: BackendError,
    provider: &str,
    bucket: &str,
    key: &str,
) -> StorageError {
    match err {
        BackendError::NotFound => StorageError::ObjectNotFound {
            bucket: bucket.to_string(),
            key: key.to_string(),
        },
        BackendError::AuthFailed(message) => StorageError::ProviderAuthFailed {
            provider: provider.to_string(),
            message,
        },
        BackendError::PresignUnsupported(reason) => StorageError::PresignUnsupported { reason },
        BackendError::ObjectTooLarge { actual_size, cap } => StorageError::ObjectTooLarge {
            size: actual_size,
            cap,
        },
        BackendError::InvalidRange { offset, size } => StorageError::InvalidRange { offset, size },
        BackendError::AlreadyExists => StorageError::ObjectExists {
            bucket: bucket.to_string(),
            key: key.to_string(),
        },
        BackendError::ReadOnly => StorageError::BucketReadOnly {
            bucket: bucket.to_string(),
        },
        BackendError::SourceChanged => StorageError::SourceChanged {
            bucket: bucket.to_string(),
            key: key.to_string(),
        },
        BackendError::Unavailable(message) => StorageError::BucketUnavailable {
            bucket: bucket.to_string(),
            stage: crate::material::Stage::Endpoint.wire_name(),
            message,
        },
        BackendError::Provider {
            inner_code,
            message,
        } => StorageError::ProviderError {
            provider: provider.to_string(),
            inner_code,
            message,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn body_too_large_serializes_with_stable_code() {
        let e = StorageError::BodyTooLarge {
            size: 20_000_000,
            cap: 10 * 1024 * 1024,
        };
        let v: Value = serde_json::to_value(&e).unwrap();
        assert_eq!(v["code"], "BODY_TOO_LARGE");
        assert_eq!(v["size"], 20_000_000);
    }

    #[test]
    fn object_not_found_includes_bucket_and_key() {
        let e = StorageError::ObjectNotFound {
            bucket: "uploads".into(),
            key: "u/1/profile.jpg".into(),
        };
        let v: Value = serde_json::to_value(&e).unwrap();
        assert_eq!(v["code"], "OBJECT_NOT_FOUND");
        assert_eq!(v["bucket"], "uploads");
        assert_eq!(v["key"], "u/1/profile.jpg");
    }

    #[test]
    fn provider_error_includes_inner_code() {
        let e = StorageError::ProviderError {
            provider: "s3".into(),
            inner_code: Some("PermanentRedirect".into()),
            message: "wrong region".into(),
        };
        let v: Value = serde_json::to_value(&e).unwrap();
        assert_eq!(v["code"], "PROVIDER_ERROR");
        assert_eq!(v["provider"], "s3");
        assert_eq!(v["inner_code"], "PermanentRedirect");
    }

    #[test]
    fn backend_not_found_maps_to_object_not_found() {
        let s = backend_error_to_storage(BackendError::NotFound, "s3", "uploads", "k");
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["code"], "OBJECT_NOT_FOUND");
    }

    #[test]
    fn backend_auth_failed_maps_to_provider_auth_failed() {
        let s =
            backend_error_to_storage(BackendError::AuthFailed("expired".into()), "s3", "u", "k");
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["code"], "PROVIDER_AUTH_FAILED");
        assert_eq!(v["provider"], "s3");
    }

    #[test]
    fn bucket_unavailable_and_invalid_range_have_stable_codes() {
        let v = serde_json::to_value(StorageError::BucketUnavailable {
            bucket: "photos".into(),
            stage: "secrets".into(),
            message: "`secret_access_key`: secret://X did not resolve".into(),
        })
        .unwrap();
        assert_eq!(v["code"], "BUCKET_UNAVAILABLE");
        assert_eq!(v["bucket"], "photos");
        assert_eq!(v["stage"], "secrets");
        let v = serde_json::to_value(StorageError::InvalidRange { offset: 9, size: 5 }).unwrap();
        assert_eq!(v["code"], "INVALID_RANGE");
        assert_eq!(v["offset"], 9);
        assert_eq!(v["size"], 5);
        let s = backend_error_to_storage(
            BackendError::InvalidRange { offset: 9, size: 5 },
            "local",
            "b",
            "k",
        );
        assert!(matches!(s, StorageError::InvalidRange { .. }));
    }

    #[test]
    fn write_errors_have_stable_codes() {
        let s = backend_error_to_storage(BackendError::AlreadyExists, "s3", "photos", "a/b.jpg");
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["code"], "OBJECT_EXISTS");
        assert_eq!(v["bucket"], "photos");
        assert_eq!(v["key"], "a/b.jpg");
        let v = serde_json::to_value(StorageError::BucketReadOnly {
            bucket: "archive".into(),
        })
        .unwrap();
        assert_eq!(
            v,
            serde_json::json!({"code": "BUCKET_READ_ONLY", "bucket": "archive"})
        );
        let v = serde_json::to_value(StorageError::UploadOffsetMismatch {
            upload_id: "u".into(),
            offset: 4,
            received: 8,
        })
        .unwrap();
        assert_eq!(v["code"], "UPLOAD_OFFSET_MISMATCH");
        assert_eq!(v["received"], 8);
        for (error, code) in [
            (
                StorageError::UploadNotFound {
                    upload_id: "u".into(),
                },
                "UPLOAD_NOT_FOUND",
            ),
            (
                StorageError::UploadIncomplete {
                    upload_id: "u".into(),
                    received: 1,
                    size: 2,
                },
                "UPLOAD_INCOMPLETE",
            ),
            (
                StorageError::ChecksumMismatch {
                    upload_id: "u".into(),
                    expected: "a".into(),
                    actual: "b".into(),
                },
                "CHECKSUM_MISMATCH",
            ),
            (
                StorageError::TooManyUploads {
                    limit: 32,
                    retry_after_seconds: 60,
                },
                "TOO_MANY_UPLOADS",
            ),
            (
                StorageError::UploadBusy {
                    budget_bytes: 1,
                    needed_bytes: 2,
                    retry_after_seconds: 60,
                },
                "UPLOAD_BUSY",
            ),
            (
                StorageError::SourceChanged {
                    bucket: "b".into(),
                    key: "k".into(),
                },
                "SOURCE_CHANGED",
            ),
            (
                StorageError::UploadAborted {
                    upload_id: "u".into(),
                    reason: "r".into(),
                },
                "UPLOAD_ABORTED",
            ),
        ] {
            assert_eq!(serde_json::to_value(&error).unwrap()["code"], code);
        }
    }

    /// `to_wire_string` expects each variant to serialize.
    #[test]
    fn every_variant_serializes() {
        let t = || "t".to_string();
        let n = u64::MAX;
        use StorageError::*;
        let all = [
            ConfigError { message: t() },
            UnknownBucket { bucket: t() },
            BucketUnavailable {
                bucket: t(),
                stage: t(),
                message: t(),
            },
            InvalidRange { offset: n, size: n },
            ObjectNotFound {
                bucket: t(),
                key: t(),
            },
            BodyTooLarge { size: n, cap: n },
            ObjectTooLarge { size: n, cap: n },
            InvalidKey { reason: t() },
            InvalidBase64 { reason: t() },
            InvalidPresignParams { reason: t() },
            PresignUnsupported { reason: t() },
            ProviderError {
                provider: t(),
                inner_code: None,
                message: t(),
            },
            ProviderAuthFailed {
                provider: t(),
                message: t(),
            },
            CfQueueAuthFailed { message: t() },
            ObjectExists {
                bucket: t(),
                key: t(),
            },
            BucketReadOnly { bucket: t() },
            UploadNotFound { upload_id: t() },
            UploadOffsetMismatch {
                upload_id: t(),
                offset: n,
                received: n,
            },
            UploadIncomplete {
                upload_id: t(),
                received: n,
                size: n,
            },
            ChecksumMismatch {
                upload_id: t(),
                expected: t(),
                actual: t(),
            },
            TooManyUploads {
                limit: usize::MAX,
                retry_after_seconds: n,
            },
            UploadBusy {
                budget_bytes: n,
                needed_bytes: n,
                retry_after_seconds: n,
            },
            SourceChanged {
                bucket: t(),
                key: t(),
            },
            UploadAborted {
                upload_id: t(),
                reason: t(),
            },
        ];
        for error in all {
            let wire: serde_json::Value = serde_json::from_str(&error.to_wire_string()).unwrap();
            assert!(wire["code"].is_string(), "{error:?}");
        }
    }

    #[test]
    fn an_unreachable_backend_is_an_unavailable_bucket() {
        let s = backend_error_to_storage(
            BackendError::Unavailable("no worker serves `drive::storage::getObject`".into()),
            "worker",
            "drive",
            "k",
        );
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["code"], "BUCKET_UNAVAILABLE");
        assert_eq!(v["bucket"], "drive");
        assert_eq!(v["stage"], "endpoint");
    }
}
