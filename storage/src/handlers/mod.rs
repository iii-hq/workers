//! RPC handlers for `storage::*` functions.

use crate::backend::Backend;
use crate::backend::worker::FunctionCaller;
use crate::config::WorkerConfig;
use crate::error::StorageError;
use crate::latest::Latest;
use crate::latest::changes::Announce;
use crate::material::BucketError;
use crate::secrets::SecretCache;
use crate::thumbnail::Thumbnails;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;

pub mod buckets;
pub mod copy_object;
pub mod delete_object;
pub mod delete_objects;
pub mod find_objects;
pub mod get_object;
pub mod head_object;
pub mod latest_objects;
pub mod list_buckets;
pub mod list_objects;
pub mod move_object;
pub mod presign_post;
pub mod presign_url;
pub mod put_object;
pub mod read_for_message;
pub mod test_bucket;
pub mod thumbnail;
pub mod upload;

/// Hard safety cap for the intentionally small inline convenience calls.
/// Direct signed HTTP transfers are the supported path for files.
pub const INLINE_BODY_CAP: u64 = 10 * 1024 * 1024;

/// `if_none_match: "*"` on a write: it succeeds only when the key holds no
/// object, atomically on the provider; otherwise nothing is written and the
/// call fails with `OBJECT_EXISTS`. `"*"` is the only value. A write that
/// takes it declares `if_none_match` in its request schema, which is how a
/// client learns the worker supports conditional creates.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize, schemars::JsonSchema,
)]
pub enum IfNoneMatch {
    #[serde(rename = "*")]
    Any,
}

/// How many bytes a base64 string decodes to, from its length and trailing
/// padding alone: exact for canonical padded base64 (4 characters carry 3
/// bytes, each `=` one fewer), which is all the decoder accepts. Lets a body
/// over a cap be refused before a decode buffer is allocated.
pub(crate) fn decoded_len(encoded: &str) -> u64 {
    let padding = encoded
        .as_bytes()
        .iter()
        .rev()
        .take(2)
        .take_while(|b| **b == b'=')
        .count() as u64;
    (encoded.len() as u64 * 3 / 4).saturating_sub(padding)
}

#[derive(Clone)]
pub struct AppState {
    /// Keyed by the **worker-facing bucket name** (config map key). Wrapped in
    /// an `RwLock` so the configuration-change handler can hot-swap the whole
    /// map without restarting the worker.
    pub backends: Arc<RwLock<HashMap<String, Arc<dyn Backend>>>>,
    /// Short-lived gate shared with the local HTTP runtime. A config update
    /// takes the write side only while publishing prepared resources; requests
    /// take the read side while choosing their backend/service generation.
    pub reconfigure_gate: Arc<RwLock<()>>,
    /// The configuration the backends were built from and why the other
    /// buckets have none. Published together with `backends`.
    pub catalog: Arc<RwLock<Catalog>>,
    /// Resolved `secret://` / `env://` values (see `crate::secrets`).
    pub secrets: Arc<SecretCache>,
    /// Open relay upload sessions (`storage::uploadStart` …).
    pub uploads: Arc<upload::Sessions>,
    /// The engine connection `provider: worker` buckets call through;
    /// `None` leaves them unavailable (tests that need none).
    pub caller: Option<Arc<dyn FunctionCaller>>,
    /// The newest files of every bucket (`storage::latestObjects`).
    pub latest: Arc<Latest>,
    /// The pictures `storage::thumbnail` makes.
    pub thumbnails: Arc<Thumbnails>,
}

/// The applied configuration, as `storage::listBuckets` reports it.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    /// The live configuration (bucket entries that failed to parse are in
    /// `config.invalid`).
    pub config: WorkerConfig,
    /// Why a configured bucket has no backend, by bucket.
    pub errors: HashMap<String, BucketError>,
    /// Why a bucket's notifications source is not running (the bucket
    /// itself works; its object events are not called).
    pub notification_errors: HashMap<String, String>,
}

impl AppState {
    pub fn new(backends: HashMap<String, Arc<dyn Backend>>) -> Self {
        Self::with_secrets(backends, Arc::new(SecretCache::default()))
    }

    pub fn with_secrets(
        backends: HashMap<String, Arc<dyn Backend>>,
        secrets: Arc<SecretCache>,
    ) -> Self {
        Self {
            backends: Arc::new(RwLock::new(backends)),
            reconfigure_gate: Arc::new(RwLock::new(())),
            catalog: Arc::new(RwLock::new(Catalog::default())),
            secrets,
            uploads: Arc::new(upload::Sessions::default()),
            caller: None,
            latest: Arc::default(),
            thumbnails: Arc::default(),
        }
    }

    /// Tell `out` when a bucket's newest files change.
    pub fn with_announcer(mut self, out: Arc<dyn Announce>) -> Self {
        self.latest = Arc::new(Latest::new(out));
        self
    }

    /// With these thumbnails.
    pub fn with_thumbnails(mut self, thumbnails: Thumbnails) -> Self {
        self.thumbnails = Arc::new(thumbnails);
        self
    }

    /// With these limits on relay upload sessions.
    pub fn with_relay_limits(mut self, limits: upload::RelayLimits) -> Self {
        self.uploads = Arc::new(upload::Sessions::new(limits));
        self
    }

    /// Call `provider: worker` buckets' functions through `caller`.
    pub fn with_caller(mut self, caller: Arc<dyn FunctionCaller>) -> Self {
        self.caller = Some(caller);
        self
    }

    /// The live backend of `bucket`: `BUCKET_UNAVAILABLE` when it is
    /// configured but could not be built, `UNKNOWN_BUCKET` when it is not
    /// configured.
    pub async fn backend(&self, bucket: &str) -> Result<Arc<dyn Backend>, StorageError> {
        let _gate = self.reconfigure_gate.read().await;
        self.backend_gated(bucket).await
    }

    /// The live backend of `bucket` for a write: as [`AppState::backend`],
    /// and `BUCKET_READ_ONLY` when the bucket is configured `read_only`.
    /// Both are read from one configuration; read-only is answered first, so
    /// a read-only bucket says so even while it is unavailable.
    pub async fn writable(&self, bucket: &str) -> Result<Arc<dyn Backend>, StorageError> {
        let _gate = self.reconfigure_gate.read().await;
        self.writable_gated(bucket).await
    }

    /// As [`AppState::writable`], with a watch on the configuration the
    /// backend was read from: the next one published that removes the
    /// bucket, changes it or makes it read-only marks the watch.
    pub async fn writable_watched(
        &self,
        bucket: &str,
    ) -> Result<(Arc<dyn Backend>, Arc<upload::Watch>), StorageError> {
        let _gate = self.reconfigure_gate.read().await;
        let backend = self.writable_gated(bucket).await?;
        let watch = self
            .uploads
            .watch(bucket, &self.catalog.read().await.config);
        Ok((backend, watch))
    }

    /// The caller holds the gate.
    async fn backend_gated(&self, bucket: &str) -> Result<Arc<dyn Backend>, StorageError> {
        if let Some(backend) = self.backends.read().await.get(bucket) {
            return Ok(backend.clone());
        }
        match self.catalog.read().await.errors.get(bucket) {
            Some(error) => Err(StorageError::BucketUnavailable {
                bucket: bucket.to_string(),
                stage: error.stage.as_str().to_string(),
                message: error.message.clone(),
            }),
            None => Err(StorageError::UnknownBucket {
                bucket: bucket.to_string(),
            }),
        }
    }

    /// The caller holds the gate.
    async fn writable_gated(&self, bucket: &str) -> Result<Arc<dyn Backend>, StorageError> {
        let read_only = self
            .catalog
            .read()
            .await
            .config
            .buckets
            .get(bucket)
            .is_some_and(|config| config.read_only());
        if read_only {
            return Err(StorageError::BucketReadOnly {
                bucket: bucket.to_string(),
            });
        }
        self.backend_gated(bucket).await
    }

    pub async fn catalog_snapshot(&self) -> Catalog {
        let _gate = self.reconfigure_gate.read().await;
        self.catalog.read().await.clone()
    }

    pub async fn backends_snapshot(&self) -> HashMap<String, Arc<dyn Backend>> {
        let _gate = self.reconfigure_gate.read().await;
        self.backends.read().await.clone()
    }
}

/// The request schema the SDK derives for a typed handler, for handlers
/// that take their payload as JSON and parse it with [`parse_request`].
pub fn schema_of<T: schemars::JsonSchema>() -> serde_json::Value {
    serde_json::to_value(
        schemars::r#gen::SchemaSettings::draft07()
            .into_generator()
            .into_root_schema_for::<T>(),
    )
    .unwrap_or(serde_json::Value::Null)
}

/// Parse a request payload. A wrong-typed field, a missing one, or (for
/// requests that deny them) an unknown key is a `CONFIG_ERROR` naming the
/// field — never echoing a string value, which may be a credential.
pub fn parse_request<T: serde::de::DeserializeOwned>(
    value: serde_json::Value,
) -> Result<T, String> {
    // The engine adds its own metadata to payloads (`_caller_worker_id`):
    // keys starting with `_` are its, never a request field.
    let mut value = value;
    if let Some(fields) = value.as_object_mut() {
        fields.retain(|key, _| !key.starts_with('_'));
    }
    serde_path_to_error::deserialize(value).map_err(|error| {
        let path = error.path().to_string();
        let reason = crate::config::sanitize_serde_error(&error.inner().to_string());
        let message = if path.is_empty() || path == "." {
            format!("invalid request: {reason}")
        } else {
            format!("invalid request: `{path}`: {reason}")
        };
        err_to_str(StorageError::ConfigError { message })
    })
}

/// The `code` and a readable message of an error, for answers that report
/// failures per item instead of failing the call.
pub fn error_parts(error: StorageError) -> (String, String) {
    let code = serde_json::to_value(&error)
        .ok()
        .and_then(|value| {
            value
                .get("code")
                .and_then(|code| code.as_str().map(str::to_string))
        })
        .unwrap_or_else(|| "PROVIDER_ERROR".to_string());
    (code, error.to_string())
}

/// Fail with `OBJECT_EXISTS` when `key` already holds an object: the early,
/// cheap check of a conditional write that would otherwise move bytes first
/// (the provider's own precondition still decides the race).
pub async fn ensure_absent(
    backend: &dyn Backend,
    bucket: &str,
    key: &str,
) -> Result<(), StorageError> {
    match backend
        .head(crate::backend::HeadReq {
            key: key.to_string(),
            ..Default::default()
        })
        .await
    {
        Ok(_) => Err(StorageError::ObjectExists {
            bucket: bucket.to_string(),
            key: key.to_string(),
        }),
        Err(crate::backend::BackendError::NotFound) => Ok(()),
        Err(error) => Err(crate::error::backend_error_to_storage(
            error,
            backend.provider(),
            bucket,
            key,
        )),
    }
}

/// JSON-string error body, mirroring database's err_to_str.
pub fn err_to_str(e: StorageError) -> String {
    e.to_wire_string()
}

/// The one rule every handler that takes an object `key` applies before the
/// request reaches a backend.
///
/// Some requests carry the key in a URL path: a path-style S3 endpoint, and the
/// presigned URLs of S3, R2 and GCS, which a browser then opens. URL parsers
/// resolve `.` and `..` segments the way the WHATWG URL standard does, where
/// `%2e` (any case) is a dot, a backslash is a slash, and a tab, CR or LF is
/// dropped. So `%2e%2e/other/x` in bucket `scratch` can be signed or served as
/// `/other/x`, another bucket. Percent-encoding the dots can't prevent that, so
/// a key with such a segment, read the way those parsers read it, is refused.
pub fn validate_key(key: &str) -> Result<(), StorageError> {
    if key.is_empty() {
        return Err(StorageError::ConfigError {
            message: "key must not be empty".into(),
        });
    }
    let as_url: String = key
        .chars()
        .filter(|c| !matches!(*c, '\t' | '\r' | '\n'))
        .collect::<String>()
        .to_ascii_lowercase()
        .replace("%2e", ".");
    if crate::backend::is_reserved_key(key) {
        return Err(StorageError::InvalidKey {
            reason: format!(
                "keys under `{}` are reserved for the worker",
                crate::backend::RESERVED_PREFIX
            ),
        });
    }
    if as_url
        .split(['/', '\\'])
        .any(|segment| matches!(segment, "." | ".."))
    {
        return Err(StorageError::InvalidKey {
            reason: "an object key with a '.' or '..' segment is not supported (a dot may also be written %2e, and a backslash counts as a slash)".into(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod request_tests {
    use super::*;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as B64;
    use serde_json::json;

    #[test]
    fn the_decoded_length_follows_the_padding() {
        for body in [
            &b""[..],
            b"a",
            b"ab",
            b"abc",
            b"abcd",
            b"abcde",
            &[0u8; 1000],
        ] {
            assert_eq!(
                decoded_len(&B64.encode(body)),
                body.len() as u64,
                "{body:?}"
            );
        }
    }

    #[derive(Debug, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct Req {
        name: String,
        #[serde(default)]
        timeout_ms: Option<u64>,
    }

    #[test]
    fn bad_requests_are_config_errors_that_name_the_field_not_the_value() {
        let err =
            parse_request::<Req>(json!({ "name": "a", "timeout_ms": "hunter2" })).unwrap_err();
        assert!(
            err.contains("CONFIG_ERROR") && err.contains("`timeout_ms`"),
            "{err}"
        );
        assert!(!err.contains("hunter2"), "{err}");
        let err =
            parse_request::<Req>(json!({ "name": "a", "create_bucket_yes": true })).unwrap_err();
        assert!(err.contains("unknown field `create_bucket_yes`"), "{err}");
        let err = parse_request::<Req>(json!({ "timeout_ms": -1 })).unwrap_err();
        assert!(err.contains("CONFIG_ERROR"), "{err}");
        assert!(parse_request::<Req>(json!({ "name": "a" })).is_ok());
        assert!(
            parse_request::<Req>(json!({ "name": "a", "_caller_worker_id": "w" })).is_ok(),
            "engine metadata is not a request field"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::mock::MockBackend;
    use serde_json::{from_value, json};

    /// Runs every handler that takes a `key` against one mock-backed bucket.
    async fn every_key_handler(state: &AppState, key: &str) -> Vec<Result<(), String>> {
        let bucket = "b";
        vec![
            super::put_object::handle(
                state,
                from_value(json!({"bucket": bucket, "key": key, "body_base64": ""})).unwrap(),
            )
            .await
            .map(|_| ()),
            super::get_object::handle(
                state,
                from_value(json!({"bucket": bucket, "key": key})).unwrap(),
            )
            .await
            .map(|_| ()),
            super::head_object::handle(
                state,
                from_value(json!({"bucket": bucket, "key": key})).unwrap(),
            )
            .await
            .map(|_| ()),
            super::delete_object::handle(
                state,
                from_value(json!({"bucket": bucket, "key": key})).unwrap(),
            )
            .await
            .map(|_| ()),
            super::presign_url::handle(
                state,
                from_value(json!({"bucket": bucket, "key": key, "method": "GET"})).unwrap(),
            )
            .await
            .map(|_| ()),
            super::presign_post::handle(
                state,
                from_value(json!({"bucket": bucket, "key": key, "content_type": "text/plain"}))
                    .unwrap(),
            )
            .await
            .map(|_| ()),
        ]
    }

    fn state() -> (AppState, Arc<MockBackend>) {
        let mock = Arc::new(MockBackend::default());
        let backends = HashMap::from([("b".to_string(), mock.clone() as Arc<dyn Backend>)]);
        (AppState::new(backends), mock)
    }

    #[tokio::test]
    async fn every_handler_refuses_the_worker_s_own_keys() {
        for key in [".iii-storage/probe/x", ".iii-storage/"] {
            let (state, mock) = state();
            for result in every_key_handler(&state, key).await {
                let err = result.expect_err(key);
                assert!(err.contains("INVALID_KEY"), "{key}: {err}");
                assert!(err.contains("reserved"), "{key}: {err}");
            }
            assert!(mock.calls.lock().unwrap().is_empty(), "{key}");
        }
        for key in ["iii-storage/x", ".iii-storagex/y", "a/.iii-storage/b"] {
            assert!(validate_key(key).is_ok(), "{key} is an ordinary key");
        }
    }

    #[tokio::test]
    async fn every_handler_refuses_a_key_with_a_dot_segment() {
        for key in [
            "..",
            ".",
            "../escape",
            "a/../b",
            "a/./b",
            "a/b/..",
            "./a",
            // As a URL parser reads them: %2e is a dot, a backslash a slash,
            // and a tab, CR or LF is dropped.
            "%2e%2e/other/x",
            ".%2E/other/x",
            "%2e./x",
            "a/%2E/b",
            "a\\..\\..\\other\\x",
            ".\t./other/x",
            "..\r\n/x",
        ] {
            let (state, mock) = state();
            for result in every_key_handler(&state, key).await {
                let err = result.expect_err(key);
                assert!(err.contains("INVALID_KEY"), "{key}: {err}");
                assert!(err.contains("'.' or '..' segment"), "{key}: {err}");
            }
            assert!(
                mock.calls.lock().unwrap().is_empty(),
                "{key} reached the backend"
            );
        }
    }

    #[tokio::test]
    async fn a_read_only_bucket_refuses_every_write_and_serves_reads() {
        let (state, mock) = state();
        let config = WorkerConfig::from_json_isolating(&json!({
            "buckets": { "b": { "provider": "local", "read_only": true } }
        }))
        .unwrap();
        assert!(config.invalid.is_empty(), "{:?}", config.invalid);
        assert!(
            crate::config::unknown_entry_keys(
                &json!({"provider": "s3", "region": "x", "read_only": true})
            )
            .is_empty()
        );
        state.catalog.write().await.config = config;
        let writes: Vec<Result<(), String>> = vec![
            put_object::handle(
                &state,
                from_value(json!({"bucket": "b", "key": "k", "body_base64": ""})).unwrap(),
            )
            .await
            .map(|_| ()),
            copy_object::handle(
                &state,
                from_value(json!({"source_bucket": "b", "source_key": "a", "bucket": "b", "key": "k"}))
                    .unwrap(),
            )
            .await
            .map(|_| ()),
            delete_object::handle(&state, from_value(json!({"bucket": "b", "key": "k"})).unwrap())
                .await
                .map(|_| ()),
            presign_post::handle(
                &state,
                from_value(json!({"bucket": "b", "key": "k", "content_type": "text/plain"}))
                    .unwrap(),
            )
            .await
            .map(|_| ()),
            presign_url::handle(
                &state,
                from_value(json!({"bucket": "b", "key": "k", "method": "PUT", "content_type": "text/plain"}))
                    .unwrap(),
            )
            .await
            .map(|_| ()),
            move_object::handle(
                &state,
                from_value(json!({"bucket": "b", "source_key": "a", "key": "k"})).unwrap(),
            )
            .await
            .map(|_| ()),
            delete_objects::handle(&state, from_value(json!({"bucket": "b", "keys": ["k"]})).unwrap())
                .await
                .map(|_| ()),
            upload::start(
                &state,
                from_value(json!({"bucket": "b", "key": "k", "size": 1})).unwrap(),
            )
            .await
            .map(|_| ()),
            multipart::create(
                &state,
                from_value(json!({"bucket": "b", "key": "k", "content_type": "text/plain", "metadata": {}}))
                    .unwrap(),
            )
            .await
            .map(|_| ()),
        ];
        for result in writes {
            let error = result.expect_err("a write to a read-only bucket");
            assert!(error.contains("BUCKET_READ_ONLY"), "{error}");
        }
        assert!(
            mock.calls.lock().unwrap().is_empty(),
            "no write reached the backend"
        );
        presign_url::handle(
            &state,
            from_value(json!({"bucket": "b", "key": "k", "method": "GET"})).unwrap(),
        )
        .await
        .expect("reads are served");
        let listed = list_buckets::handle(&state, list_buckets::ListBucketsReq {})
            .await
            .unwrap();
        assert!(listed.buckets.iter().any(|b| b.name == "b" && b.read_only));
    }

    #[test]
    fn conditional_writes_are_declared_in_their_request_schemas() {
        for schema in [
            schema_of::<put_object::PutReq>(),
            schema_of::<copy_object::CopyReq>(),
            schema_of::<presign_url::PresignReq>(),
            schema_of::<multipart::CompleteReq>(),
            schema_of::<move_object::MoveReq>(),
            schema_of::<upload::StartReq>(),
        ] {
            assert!(
                schema["properties"].get("if_none_match").is_some(),
                "{schema}"
            );
            assert!(schema.to_string().contains(r#""enum":["*"]"#), "{schema}");
        }
    }

    #[tokio::test]
    async fn dots_that_are_not_a_whole_segment_are_fine() {
        for key in [
            "a.b",
            "...",
            "..a",
            "a..",
            ".hidden",
            "a/.b/c..d",
            "dir/my file&+%.txt",
            "a%2eb",
            "%2e%2e%2e",
            "back\\slash.txt",
        ] {
            let (state, mock) = state();
            for result in every_key_handler(&state, key).await {
                if let Err(err) = result {
                    assert!(!err.contains("INVALID_KEY"), "{key}: {err}");
                }
            }
            assert_eq!(mock.calls.lock().unwrap().len(), 6, "{key}");
        }
    }
}

pub mod multipart;
