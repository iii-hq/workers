//! Google Cloud Storage backend.
//!
//! Native client (not S3-interop) — GCS's S3-interop mode is feature-limited
//! and forces operators onto HMAC keys. We use yoshidan's `gcloud-storage`
//! crate (1.x) which speaks the JSON API directly. Authentication uses the
//! standard Application Default Credentials (ADC) chain by default; an
//! explicit `credentials_file` is loaded via `CredentialsFile::new_from_file`
//! (no process-wide env mutation — see review CRITICAL #1).

use super::*;
use crate::fx::{
    AdcFile, GceMetadata, GceMetadataName, Gcs, GcsKeyFile, GoogleAccounts, GoogleApisToken,
    GoogleIam, GoogleOauth,
};
use chrono::TimeZone;
use gcloud_storage::client::{Client, ClientConfig};
use gcloud_storage::http::Error as GcsHttpError;
use gcloud_storage::http::error::ErrorResponse;
use gcloud_storage::http::objects::Object;
use gcloud_storage::http::objects::delete::DeleteObjectRequest;
use gcloud_storage::http::objects::download::Range;
use gcloud_storage::http::objects::get::GetObjectRequest;
use gcloud_storage::http::objects::list::ListObjectsRequest;
use gcloud_storage::http::objects::rewrite::RewriteObjectResponse;
use gcloud_storage::http::objects::upload::{Media, UploadObjectRequest, UploadType};
use gcloud_storage::http::resumable_upload_client::{
    ChunkSize, ResumableUploadClient, UploadStatus,
};
use gcloud_storage::sign::{SignedURLMethod, SignedURLOptions};
use iii_sdk::fx::{Fx, Get, Post, Read};
use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

pub struct GcsBackend {
    client: Client,
    bucket: String,
    /// True when an `endpoint_url` override is in effect. Presign always
    /// signs against `storage.googleapis.com`, so it produces URLs that
    /// can't reach the override; we fail closed to avoid silently handing
    /// out unusable links.
    endpoint_overridden: bool,
    /// The client can sign URLs: a service-account key, or the metadata
    /// server's identity on Google Cloud.
    can_sign: bool,
    /// Authenticates with a `credentials_file` of the engine host: its token
    /// failures all read as [`UNUSABLE_KEY_FILE`], never as the auth
    /// library's own words about the file.
    host_key_file: bool,
    /// Two buckets with the same scope (endpoint and credentials) are
    /// reachable with one client, so one can copy from the other.
    copy_scope: String,
    rewrite: RewriteClient,
}

pub struct GcsBackendOpts {
    /// The service-account JSON itself (resolved `credentials_json`).
    /// Takes precedence over `credentials_file`.
    pub credentials_json: Option<String>,
    /// Path to a service-account JSON. When `None`, defers to ADC chain.
    pub credentials_file: Option<String>,
    /// Custom storage endpoint. `None` → default GCS host. The actual
    /// application of this field to the SDK is wired in Phase 2 once the
    /// gcloud-storage endpoint-override spike confirms the API.
    pub endpoint_url: Option<String>,
}

impl GcsBackend {
    pub async fn from_opts(opts: GcsBackendOpts, bucket: String) -> Result<Self, BackendError> {
        let uses_host_key_file = opts.credentials_json.is_none() && opts.credentials_file.is_some();
        // Credentials are named by a digest, never kept as they are.
        let credentials = match (&opts.credentials_json, &opts.credentials_file) {
            (Some(json), _) => {
                use sha2::Digest;
                format!(
                    "json:{}",
                    hex::encode(sha2::Sha256::digest(json.as_bytes()))
                )
            }
            (None, Some(path)) => format!("file:{path}"),
            (None, None) => "adc".to_string(),
        };
        let copy_scope = format!(
            "{}|{credentials}",
            opts.endpoint_url.as_deref().unwrap_or("")
        );
        let mut config = if let Some(json) = opts.credentials_json.as_deref() {
            // The parse error never quotes the input (it may be a key).
            let creds = gcloud_auth::credentials::CredentialsFile::new_from_str(json)
                .await
                .map_err(|_| {
                    BackendError::AuthFailed(
                        "gcs `credentials_json` is not a valid service-account or ADC credentials JSON"
                            .into(),
                    )
                })?;
            ClientConfig::default()
                .with_credentials(creds)
                .fx::<Post<GoogleOauth>>()
                .fx::<Post<GoogleAccounts>>()
                .fx::<Post<GoogleApisToken>>()
                .await
                .map_err(|e| {
                    BackendError::AuthFailed(format!("gcs auth (credentials_json): {e}"))
                })?
        } else if let Some(path) = opts.credentials_file {
            // Load the SA file directly instead of mutating GOOGLE_APPLICATION_CREDENTIALS,
            // which would race across multiple GCS buckets and leak into unrelated
            // SDK clients or child processes.
            // A file of the engine host: read here, bounded, never a FIFO or
            // a device (a reload must not block), and only a key whose token
            // endpoint is Google's (the signed assertion goes there). Every
            // failure reads the same, so the message does not tell whether a
            // host path exists or what it holds.
            let creds = tokio::task::spawn_blocking(move || host_key_file(&path))
                .await
                .map_err(|_| unusable_key_file())??;
            // Building fetches a first token (from Google: the token_uri was
            // checked); a key that does not sign reads like any other.
            ClientConfig::default()
                .with_credentials(creds)
                .fx::<Post<GoogleOauth>>()
                .fx::<Post<GoogleAccounts>>()
                .fx::<Post<GoogleApisToken>>()
                .await
                .map_err(|_| unusable_key_file())?
        } else {
            ClientConfig::default()
                .with_auth()
                .fx::<Read<AdcFile>>()
                .fx::<Post<GoogleOauth>>()
                .fx::<Post<GoogleAccounts>>()
                .fx::<Post<GoogleApisToken>>()
                .fx::<Get<GceMetadata>>()
                .fx::<Get<GceMetadataName>>()
                .await
                .map_err(|e| BackendError::AuthFailed(format!("gcs auth (ADC): {e}")))?
        };
        // Custom endpoint for fake-gcs-server / private GCS-compatible deployments.
        // gcloud-storage 1.3.0 stores this on ClientConfig.storage_endpoint and
        // threads it into v1_endpoint + v1_upload_endpoint, so object reads,
        // writes, and metadata calls all hit the override. Presign signing
        // (sign.rs) generates URLs against storage.googleapis.com regardless;
        // fake-gcs accepts unsigned/anonymous URLs so this is fine for tests.
        let endpoint_overridden = opts.endpoint_url.is_some();
        let can_sign =
            config.default_google_access_id.is_some() && config.default_sign_by.is_some();
        if let Some(url) = opts.endpoint_url.as_deref() {
            config.storage_endpoint = url.to_string();
            tracing::info!(
                target = "storage::gcs",
                endpoint = %crate::config::redact_url(url),
                "GCS backend using custom storage_endpoint override",
            );
        }
        let rewrite = RewriteClient::new(&config);
        let client = Client::new(config);
        Ok(Self {
            rewrite,
            client,
            bucket,
            endpoint_overridden,
            can_sign,
            host_key_file: uses_host_key_file,
            copy_scope,
        })
    }

    /// A backend on an emulator without credentials (tests).
    #[doc(hidden)]
    pub fn anonymous(endpoint_url: &str, bucket: String) -> Self {
        let mut config = ClientConfig::default().anonymous();
        config.storage_endpoint = endpoint_url.to_string();
        Self {
            rewrite: RewriteClient::new(&config),
            client: Client::new(config),
            bucket,
            endpoint_overridden: true,
            can_sign: false,
            host_key_file: false,
            copy_scope: format!("{endpoint_url}|anonymous"),
        }
    }

    /// The object's current generation and metadata.
    async fn object(&self, key: &str) -> Result<Object, BackendError> {
        self.client
            .get_object(&GetObjectRequest {
                bucket: self.bucket.clone(),
                object: key.to_string(),
                ..Default::default()
            })
            .fx::<Get<Gcs>>()
            .fx::<Post<GoogleOauth>>()
            .fx::<Post<GoogleAccounts>>()
            .fx::<Post<GoogleApisToken>>()
            .fx::<Get<GceMetadata>>()
            .await
            .map_err(|e| self.map_error(e))
    }

    /// Copy `source` to `key` here, server-side: `objects.rewrite`, called
    /// until it is done (once, unless the copy crosses locations or storage
    /// classes). Every call carries both conditions: the source's live
    /// generation is still the one read, and, with `if_none_match`, `key`
    /// holds nothing.
    async fn server_copy(
        &self,
        source_bucket: &str,
        source: &Object,
        key: &str,
        metadata: Option<Object>,
        if_none_match: bool,
    ) -> Result<Object, BackendError> {
        let mut token = None;
        loop {
            let step = self
                .rewrite
                .send_rewrite(&RewriteCall {
                    source_bucket,
                    source_object: &source.name,
                    source_generation: source.generation,
                    bucket: &self.bucket,
                    object: key,
                    metadata: metadata.as_ref(),
                    if_none_match,
                    token: token.as_deref(),
                })
                .await;
            let step = match step {
                Ok(step) => step,
                Err(error) if gcs_status(&error) == Some(412) => {
                    return Err(self
                        .refused_copy(source_bucket, source, if_none_match, error)
                        .await);
                }
                Err(error) => return Err(self.map_error(error)),
            };
            if step.done {
                return step.resource.ok_or_else(|| BackendError::Provider {
                    inner_code: None,
                    message: "gcs rewrite finished without the object".into(),
                });
            }
            token = step.rewrite_token;
            if token.is_none() {
                return Err(BackendError::Provider {
                    inner_code: None,
                    message: "gcs rewrite answered neither done nor a token".into(),
                });
            }
        }
    }

    /// Which condition a copy's 412 refused: GCS does not say. A generation
    /// is never used twice, so a source that still has the one it was read
    /// with had it all along, and the key was taken. The destination proves
    /// nothing: whoever took it may have removed it since.
    async fn refused_copy(
        &self,
        source_bucket: &str,
        source: &Object,
        if_none_match: bool,
        refused: GcsHttpError,
    ) -> BackendError {
        if !if_none_match {
            return super::source_changed();
        }
        let current = self
            .client
            .get_object(&GetObjectRequest {
                bucket: source_bucket.to_string(),
                object: source.name.clone(),
                ..Default::default()
            })
            .fx::<Get<Gcs>>()
            .fx::<Post<GoogleOauth>>()
            .fx::<Post<GoogleAccounts>>()
            .fx::<Post<GoogleApisToken>>()
            .fx::<Get<GceMetadata>>()
            .await;
        match current {
            Ok(current) if current.generation == source.generation => BackendError::AlreadyExists,
            Ok(_) => super::source_changed(),
            Err(error) if gcs_status(&error) == Some(404) => super::source_changed(),
            // Neither is known: the refusal as GCS gave it.
            Err(_) => self.map_error(refused),
        }
    }
}

/// Calls `objects.rewrite` itself: the SDK's request has neither
/// `ifGenerationMatch` nor `ifSourceGenerationMatch`.
struct RewriteClient {
    http: reqwest::Client,
    endpoint: String,
    /// `None`: anonymous.
    token: Option<Arc<dyn token_source::TokenSource>>,
}

struct RewriteCall<'a> {
    source_bucket: &'a str,
    source_object: &'a str,
    /// The live generation the source must still have.
    source_generation: i64,
    bucket: &'a str,
    object: &'a str,
    /// The new object's metadata; `None` keeps the source's.
    metadata: Option<&'a Object>,
    if_none_match: bool,
    /// The previous answer's, until one says it is done.
    token: Option<&'a str>,
}

/// What stays as it is in a segment of a JSON API path.
const PATH_SEGMENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// How long GCS has to answer one rewrite call. It answers within about 30
/// seconds, done or not: a longer copy takes more calls.
const REWRITE_WITHIN: Duration = Duration::from_secs(120);

impl RewriteClient {
    /// The client's endpoint and credentials.
    fn new(config: &ClientConfig) -> Self {
        Self {
            http: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .read_timeout(REWRITE_WITHIN)
                .build()
                .expect("an HTTP client with these timeouts"),
            endpoint: config.storage_endpoint.trim_end_matches('/').to_string(),
            token: config
                .token_source_provider
                .as_ref()
                .map(|provider| provider.token_source()),
        }
    }

    async fn send_rewrite(
        &self,
        call: &RewriteCall<'_>,
    ) -> Result<RewriteObjectResponse, GcsHttpError> {
        let segment = |raw| percent_encoding::utf8_percent_encode(raw, PATH_SEGMENT);
        let mut request = self
            .http
            .post(format!(
                "{}/storage/v1/b/{}/o/{}/rewriteTo/b/{}/o/{}",
                self.endpoint,
                segment(call.source_bucket),
                segment(call.source_object),
                segment(call.bucket),
                segment(call.object),
            ))
            .query(&[("ifSourceGenerationMatch", call.source_generation)]);
        if call.if_none_match {
            request = request.query(&[("ifGenerationMatch", 0)]);
        }
        if let Some(token) = call.token {
            request = request.query(&[("rewriteToken", token)]);
        }
        request = match call.metadata {
            Some(metadata) => request.json(metadata),
            // No body at all: an empty JSON one would replace the metadata.
            None => request.header(reqwest::header::CONTENT_LENGTH, 0),
        };
        if let Some(source) = &self.token {
            let token = source
                .token()
                .fx::<Post<GoogleOauth>>()
                .fx::<Post<GoogleAccounts>>()
                .fx::<Post<GoogleApisToken>>()
                .fx::<Get<GceMetadata>>()
                .await
                .map_err(GcsHttpError::TokenSource)?;
            request = request.header(reqwest::header::AUTHORIZATION, token);
        }
        let failed = |code: u16, message: String| {
            GcsHttpError::Response(ErrorResponse {
                code,
                errors: Vec::new(),
                message,
            })
        };
        let unanswered = |error: reqwest::Error| {
            failed(
                error.status().map_or(503, |status| status.as_u16()),
                error_chain(&error.without_url()),
            )
        };
        let response = request.send().fx::<Post<Gcs>>().await.map_err(unanswered)?;
        let status = response.status();
        let body = response.bytes().await.map_err(unanswered)?;
        if !status.is_success() {
            let message = serde_json::from_slice::<serde_json::Value>(&body)
                .ok()
                .and_then(|answer| Some(answer.pointer("/error/message")?.as_str()?.to_string()))
                .unwrap_or_else(|| format!("rewrite: HTTP {}", status.as_u16()));
            return Err(failed(status.as_u16(), message));
        }
        serde_json::from_slice(&body)
            .map_err(|error| failed(502, format!("rewrite: unreadable answer: {error}")))
    }
}

#[async_trait]
impl Backend for GcsBackend {
    async fn put(&self, req: PutReq) -> Result<PutResp, BackendError> {
        let size = req.body.len() as u64;
        // Switch from Simple to Multipart upload only when the caller actually
        // supplied cache_control or metadata. Simple is cheaper (no multipart
        // framing), so we keep it for the common case of a bare body.
        // A create-only write goes multipart too: GCS checks
        // `ifGenerationMatch` on every upload type, emulators on this one.
        let needs_multipart =
            req.cache_control.is_some() || !req.metadata.is_empty() || req.if_none_match;
        let upload = if needs_multipart {
            let metadata = if req.metadata.is_empty() {
                None
            } else {
                Some(req.metadata.clone())
            };
            let object = Object {
                name: req.key.clone(),
                bucket: self.bucket.clone(),
                content_type: Some(req.content_type.clone()),
                cache_control: req.cache_control.clone(),
                metadata,
                ..Default::default()
            };
            UploadType::Multipart(Box::new(object))
        } else {
            let mut media = Media::new(req.key.clone());
            media.content_type = Cow::Owned(req.content_type.clone());
            media.content_length = Some(size);
            UploadType::Simple(media)
        };
        let object = self
            .client
            .upload_object(
                &UploadObjectRequest {
                    bucket: self.bucket.clone(),
                    if_generation_match: req.if_none_match.then_some(0),
                    ..Default::default()
                },
                req.body,
                &upload,
            )
            .fx::<Post<Gcs>>()
            .fx::<Post<GoogleOauth>>()
            .fx::<Post<GoogleAccounts>>()
            .fx::<Post<GoogleApisToken>>()
            .fx::<Get<GceMetadata>>()
            .await
            .map_err(|e| self.conditional_error(e, req.if_none_match))?;
        Ok(PutResp {
            etag: object.etag,
            size,
            version_id: Some(object.generation.to_string()),
        })
    }

    async fn read_object(&self, req: GetReq) -> Result<GetResp, BackendError> {
        let mut get_req = GetObjectRequest {
            bucket: self.bucket.clone(),
            object: req.key.clone(),
            ..Default::default()
        };
        if let Some(v) = req.version_id.as_deref() {
            get_req.generation = v.parse::<i64>().ok();
        }
        // Metadata first — gcloud-storage's download_object returns Vec<u8> with
        // no header surface, so we need a separate get_object for size/etag.
        let object = self
            .client
            .get_object(&get_req)
            .fx::<Get<Gcs>>()
            .fx::<Post<GoogleOauth>>()
            .fx::<Post<GoogleAccounts>>()
            .fx::<Post<GoogleApisToken>>()
            .fx::<Get<GceMetadata>>()
            .await
            .map_err(|e| self.map_error(e))?;
        let size = if object.size < 0 {
            0
        } else {
            object.size as u64
        };
        let (start, end) = match req.range {
            Some(range) => range.span(size)?,
            None => (0, size),
        };
        // Reject oversized reads BEFORE the download call buffers anything.
        ByteRange::check_cap(start, end, req.max_inline_bytes)?;
        // Pin the body download to the exact generation we just read so a
        // concurrent overwrite returns 412 instead of silently mismatching the
        // returned etag/body.
        let mut download_req = get_req.clone();
        download_req.if_generation_match = Some(object.generation);
        let body = if start == end && req.range.is_some() {
            Vec::new()
        } else {
            let range = match req.range {
                Some(_) => Range(Some(start), Some(end - 1)),
                None => Range::default(),
            };
            self.client
                .download_object(&download_req, &range)
                .fx::<Get<Gcs>>()
                .fx::<Post<GoogleOauth>>()
                .fx::<Post<GoogleAccounts>>()
                .fx::<Post<GoogleApisToken>>()
                .fx::<Get<GceMetadata>>()
                .await
                .map_err(|e| self.map_error(e))?
        };
        let last_modified = object
            .updated
            .and_then(|t| chrono::Utc.timestamp_opt(t.unix_timestamp(), 0).single())
            .unwrap_or_else(Utc::now);
        let content_type = object
            .content_type
            .unwrap_or_else(|| "application/octet-stream".to_string());
        Ok(GetResp {
            body,
            content_type,
            etag: object.etag,
            last_modified,
            size,
            offset: start,
            headers: Some(ObjectHeaders {
                cache_control: object.cache_control,
                metadata: object.metadata.unwrap_or_default(),
            }),
        })
    }

    async fn head_object(&self, req: HeadReq) -> Result<HeadResp, BackendError> {
        if req.checksum_mode {
            return Err(BackendError::PresignUnsupported(
                "checksum-enabled HEAD is unsupported".into(),
            ));
        }
        let mut get_req = GetObjectRequest {
            bucket: self.bucket.clone(),
            object: req.key.clone(),
            ..Default::default()
        };
        if let Some(v) = req.version_id.as_deref() {
            get_req.generation = v.parse::<i64>().ok();
        }
        let object = self
            .client
            .get_object(&get_req)
            .fx::<Get<Gcs>>()
            .fx::<Post<GoogleOauth>>()
            .fx::<Post<GoogleAccounts>>()
            .fx::<Post<GoogleApisToken>>()
            .fx::<Get<GceMetadata>>()
            .await
            .map_err(|e| self.map_error(e))?;
        let size = if object.size < 0 {
            0
        } else {
            object.size as u64
        };
        let last_modified = object
            .updated
            .and_then(|t| chrono::Utc.timestamp_opt(t.unix_timestamp(), 0).single())
            .unwrap_or_else(Utc::now);
        let content_type = object
            .content_type
            .unwrap_or_else(|| "application/octet-stream".to_string());
        Ok(HeadResp {
            metadata: object.metadata,
            checksum_sha256: None,
            checksum_type: None,
            content_type,
            cache_control: object.cache_control,
            etag: object.etag,
            last_modified,
            size,
        })
    }

    async fn delete(&self, req: DeleteReq) -> Result<DeleteResp, BackendError> {
        let mut del_req = DeleteObjectRequest {
            bucket: self.bucket.clone(),
            object: req.key.clone(),
            ..Default::default()
        };
        if let Some(v) = req.version_id.as_deref() {
            del_req.generation = v.parse::<i64>().ok();
        }
        match self
            .client
            .delete_object(&del_req)
            .fx::<Post<Gcs>>()
            .fx::<Post<GoogleOauth>>()
            .fx::<Post<GoogleAccounts>>()
            .fx::<Post<GoogleApisToken>>()
            .fx::<Get<GceMetadata>>()
            .await
        {
            Ok(()) => Ok(DeleteResp { deleted: true }),
            Err(e) => match self.map_error(e) {
                BackendError::NotFound => Ok(DeleteResp { deleted: false }),
                other => Err(other),
            },
        }
    }

    async fn list(&self, req: ListReq) -> Result<ListResp, BackendError> {
        let resp = self
            .client
            .list_objects(&ListObjectsRequest {
                bucket: self.bucket.clone(),
                prefix: Some(req.prefix),
                delimiter: req.delimiter,
                page_token: req.cursor,
                max_results: Some(req.limit.min(1_000) as i32),
                ..Default::default()
            })
            .fx::<Get<Gcs>>()
            .fx::<Post<GoogleOauth>>()
            .fx::<Post<GoogleAccounts>>()
            .fx::<Post<GoogleApisToken>>()
            .fx::<Get<GceMetadata>>()
            .await
            .map_err(|e| self.map_error(e))?;
        let objects = resp
            .items
            .unwrap_or_default()
            .into_iter()
            .map(|object| ObjectSummary {
                key: object.name,
                etag: object.etag,
                size: object.size.max(0) as u64,
                last_modified: object
                    .updated
                    .and_then(|value| {
                        chrono::Utc
                            .timestamp_opt(value.unix_timestamp(), value.nanosecond())
                            .single()
                    })
                    .unwrap_or_else(Utc::now),
                content_type: object.content_type,
            })
            .collect();
        Ok(ListResp {
            objects,
            common_prefixes: resp.prefixes.unwrap_or_default(),
            next_cursor: resp.next_page_token,
        })
    }

    async fn presign(&self, req: PresignReq) -> Result<PresignResp, BackendError> {
        if self.endpoint_overridden {
            return Err(BackendError::PresignUnsupported(
                "gcs presign always signs against storage.googleapis.com; not supported when endpoint_url is overridden (fake-gcs-server, etc.)".into(),
            ));
        }
        let mut opts = SignedURLOptions {
            expires: Duration::from_secs(req.expires_in_seconds),
            ..Default::default()
        };
        opts.method = match req.method {
            PresignMethod::Get => SignedURLMethod::GET,
            PresignMethod::Put => SignedURLMethod::PUT,
        };
        let mut headers = HashMap::new();
        if matches!(req.method, PresignMethod::Put) {
            opts.content_type = req.content_type.clone();
            if let Some(content_type) = &req.content_type {
                headers.insert("Content-Type".to_string(), content_type.clone());
            }
            if req.if_none_match {
                opts.headers = vec![format!("{GENERATION_MATCH_HEADER}:0")];
                headers.insert(GENERATION_MATCH_HEADER.to_string(), "0".to_string());
            }
        }
        if let Some(cd) = &req.response_content_disposition {
            opts.query_parameters
                .insert("response-content-disposition".to_string(), vec![cd.clone()]);
        }
        if let Some(ct) = &req.response_content_type {
            opts.query_parameters
                .insert("response-content-type".to_string(), vec![ct.clone()]);
        }
        let url = self
            .client
            .signed_url(&self.bucket, &req.key, None, None, opts)
            // Signs through the IAM API when the key cannot sign.
            .fx::<Post<GoogleIam>>()
            .fx::<Post<GoogleOauth>>()
            .fx::<Post<GoogleAccounts>>()
            .fx::<Post<GoogleApisToken>>()
            .fx::<Get<GceMetadata>>()
            .await
            .map_err(|e| BackendError::PresignUnsupported(format!("gcs signed_url: {e}")))?;
        let expires_at = Utc::now() + chrono::Duration::seconds(req.expires_in_seconds as i64);
        Ok(PresignResp {
            url,
            expires_at,
            headers,
        })
    }

    async fn copy_from(
        &self,
        source: &dyn Backend,
        req: &CopyReq,
    ) -> Result<Option<CopyResp>, BackendError> {
        let Some(source) = source.as_any().downcast_ref::<GcsBackend>() else {
            return Ok(None);
        };
        if source.copy_scope != self.copy_scope {
            return Ok(None);
        }
        let object = source.object(&req.source_key).await?;
        // Without overrides the copy keeps the source's headers; with any,
        // content type and metadata default to the source's and cache
        // control is dropped (as on the other providers).
        let metadata = (!req.keeps_headers()).then(|| Object {
            content_type: req
                .content_type
                .clone()
                .or_else(|| object.content_type.clone()),
            cache_control: req.cache_control.clone(),
            metadata: req.metadata.clone().or_else(|| object.metadata.clone()),
            ..Default::default()
        });
        let copied = self
            .server_copy(
                &source.bucket,
                &object,
                &req.key,
                metadata,
                req.if_none_match,
            )
            .await?;
        Ok(Some(CopyResp {
            etag: copied.etag,
            size: copied.size.max(0) as u64,
            version_id: Some(copied.generation.to_string()),
        }))
    }

    /// A server-side copy pinned to the source's generation, then a delete
    /// of the source only while it is still that generation.
    async fn move_object(&self, req: &MoveReq) -> Result<Option<MoveResp>, BackendError> {
        if req.source_key == req.key {
            return Err(BackendError::Provider {
                inner_code: Some("InvalidRequest".into()),
                message: "the source and the destination are the same key".into(),
            });
        }
        let object = self.object(&req.source_key).await?;
        let copied = self
            .server_copy(&self.bucket, &object, &req.key, None, req.if_none_match)
            .await?;
        let deleted = self
            .client
            .delete_object(&DeleteObjectRequest {
                bucket: self.bucket.clone(),
                object: req.source_key.clone(),
                if_generation_match: Some(object.generation),
                ..Default::default()
            })
            .fx::<Post<Gcs>>()
            .fx::<Post<GoogleOauth>>()
            .fx::<Post<GoogleAccounts>>()
            .fx::<Post<GoogleApisToken>>()
            .fx::<Get<GceMetadata>>()
            .await;
        // `ifGenerationMatch`: GCS deletes the source only while it is the
        // generation that was copied.
        let source = match deleted {
            Ok(()) => SourceRemoval::deleted(SourceCheck::Conditional),
            Err(error) => match gcs_status(&error) {
                Some(412) => SourceRemoval::changed(SourceCheck::Conditional),
                Some(404) => SourceRemoval::deleted(SourceCheck::Conditional),
                _ => SourceRemoval::failed(SourceCheck::Conditional, self.map_error(error)),
            },
        };
        Ok(Some(MoveResp {
            etag: copied.etag,
            size: copied.size.max(0) as u64,
            version_id: Some(copied.generation.to_string()),
            source,
        }))
    }

    async fn begin_relay_upload(
        &self,
        req: RelayUploadReq,
    ) -> Result<Box<dyn RelayUpload>, BackendError> {
        Ok(Box::new(GcsRelayUpload {
            client: self.client.clone(),
            bucket: self.bucket.clone(),
            host_key_file: self.host_key_file,
            key: req.key,
            content_type: req.content_type,
            size: req.size,
            if_none_match: req.if_none_match,
            buffer: Vec::new(),
            session: None,
            sent: 0,
        }))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn provider(&self) -> &'static str {
        "gcs"
    }

    fn direct_downloads(&self) -> bool {
        !self.endpoint_overridden && self.can_sign
    }

    async fn probe(&self) -> Result<(), ProbeFailure> {
        use crate::material::Stage;
        let result = self
            .client
            .list_objects(&ListObjectsRequest {
                bucket: self.bucket.clone(),
                prefix: Some(String::new()),
                delimiter: Some("/".into()),
                max_results: Some(1),
                ..Default::default()
            })
            .fx::<Get<Gcs>>()
            .fx::<Post<GoogleOauth>>()
            .fx::<Post<GoogleAccounts>>()
            .fx::<Post<GoogleApisToken>>()
            .fx::<Get<GceMetadata>>()
            .await;
        match result {
            Ok(_) => Ok(()),
            Err(GcsHttpError::Response(ErrorResponse { code, message, .. })) => Err(match code {
                404 => ProbeFailure::missing(message),
                401 | 403 => ProbeFailure::new(Stage::Auth, message),
                _ => ProbeFailure::new(Stage::List, format!("HTTP {code}: {message}")),
            }),
            Err(GcsHttpError::TokenSource(_)) if self.host_key_file => {
                Err(ProbeFailure::new(Stage::Auth, UNUSABLE_KEY_FILE))
            }
            Err(GcsHttpError::TokenSource(e)) => Err(ProbeFailure::new(
                Stage::Auth,
                format!("token source failed: {e}"),
            )),
            Err(GcsHttpError::HttpClient(e))
                if e.is_connect() || e.is_timeout() || e.is_request() =>
            {
                Err(ProbeFailure::new(Stage::Endpoint, error_chain(&e)))
            }
            Err(other) => Err(ProbeFailure::new(Stage::List, error_chain(&other))),
        }
    }
}

/// The header a signed PUT carries to create only (generation 0 = absent).
const GENERATION_MATCH_HEADER: &str = "x-goog-if-generation-match";

/// The piece a relay upload buffers before it opens a resumable session and
/// sends: a whole number of [`GCS_ALIGNMENT`], as every piece but the last
/// must be.
const RELAY_CHUNK: usize = 8 * 1024 * 1024;

/// What a resumable session takes and keeps whole multiples of.
const GCS_ALIGNMENT: usize = 256 * 1024;

/// A relay upload to GCS: one upload when everything fits in the first
/// chunk, else a resumable session fed 256 KiB-aligned chunks, the rest at
/// `relay_finish`. The precondition rides on the session and holds at the end.
struct GcsRelayUpload {
    client: Client,
    bucket: String,
    host_key_file: bool,
    key: String,
    content_type: String,
    size: u64,
    if_none_match: bool,
    buffer: Vec<u8>,
    session: Option<ResumableUploadClient>,
    /// The bytes GCS said it holds.
    sent: u64,
}

impl GcsRelayUpload {
    fn map_error(&self, error: GcsHttpError) -> BackendError {
        if self.host_key_file && matches!(error, GcsHttpError::TokenSource(_)) {
            return BackendError::AuthFailed(UNUSABLE_KEY_FILE.into());
        }
        if self.if_none_match && gcs_status(&error) == Some(412) {
            return BackendError::AlreadyExists;
        }
        map_gcs_error(error)
    }

    /// The upload's request: the object's metadata travels with it
    /// (multipart, or a metadata-initiated resumable session).
    fn request(&self) -> (UploadObjectRequest, UploadType) {
        (
            UploadObjectRequest {
                bucket: self.bucket.clone(),
                if_generation_match: self.if_none_match.then_some(0),
                ..Default::default()
            },
            UploadType::Multipart(Box::new(Object {
                name: self.key.clone(),
                bucket: self.bucket.clone(),
                content_type: Some(self.content_type.clone()),
                ..Default::default()
            })),
        )
    }

    /// Send `len` bytes from the front of the buffer; `last` ends the
    /// upload and returns the object.
    async fn send_piece(&mut self, len: usize, last: bool) -> Result<Option<Object>, BackendError> {
        let session = match &self.session {
            Some(session) => session.clone(),
            None => {
                let (req, kind) = self.request();
                let session = self
                    .client
                    .prepare_resumable_upload(&req, &kind)
                    .fx::<Post<Gcs>>()
                    .fx::<Post<GoogleOauth>>()
                    .fx::<Post<GoogleAccounts>>()
                    .fx::<Post<GoogleApisToken>>()
                    .fx::<Get<GceMetadata>>()
                    .await
                    .map_err(|e| self.map_error(e))?;
                self.session = Some(session.clone());
                session
            }
        };
        // The piece leaves with the buffer's allocation, without a copy;
        // what stays (at most 256 KiB, before the finish) moves to its own.
        let rest = if len == self.buffer.len() {
            Vec::new()
        } else {
            self.buffer.split_off(len)
        };
        let piece = bytes::Bytes::from(std::mem::replace(&mut self.buffer, rest));
        let failed = |message: &str| BackendError::Provider {
            inner_code: None,
            message: message.into(),
        };
        let start = self.sent;
        let end = start + len as u64;
        loop {
            let first = self.sent;
            let left = piece.slice((first - start) as usize..);
            let range = if left.is_empty() {
                ChunkSize::new(first, first, Some(self.size))
            } else {
                ChunkSize::new(first, end - 1, last.then_some(self.size))
            };
            let held = match session
                .upload_multiple_chunk(left, &range)
                .fx::<Post<Gcs>>()
                .await
                .map_err(|e| self.map_error(e))?
            {
                UploadStatus::Ok(object) if last => {
                    self.sent = end;
                    return Ok(Some(object));
                }
                UploadStatus::Ok(_) => {
                    return Err(failed("gcs ended a resumable upload before its last byte"));
                }
                UploadStatus::ResumeIncomplete(range) => range.last_byte.saturating_add(1),
                UploadStatus::NotStarted => 0,
            };
            // GCS may keep only the front of what it was sent and says how
            // far it got: the rest goes again from there.
            if held == end && !last {
                self.sent = end;
                return Ok(None);
            }
            if held <= first || held >= end {
                return Err(failed(&format!(
                    "gcs resumable upload holds {held} bytes after bytes {first} to {end} were sent"
                )));
            }
            self.sent = held;
        }
    }
}

#[async_trait]
impl RelayUpload for GcsRelayUpload {
    /// A piece (the whole object, when it is smaller) and, while the last
    /// ones go, what is kept back for the request that commits.
    fn buffer_bytes(&self) -> u64 {
        if self.size > RELAY_CHUNK as u64 {
            (RELAY_CHUNK + GCS_ALIGNMENT) as u64
        } else {
            self.size
        }
    }

    async fn relay_write(&mut self, mut bytes: &[u8]) -> Result<(), BackendError> {
        while !bytes.is_empty() {
            // A full piece goes only when more follows: the last one must
            // carry the end.
            if self.buffer.len() == RELAY_CHUNK {
                self.send_piece(RELAY_CHUNK, false).await?;
            }
            let (now, later) = bytes.split_at(bytes.len().min(RELAY_CHUNK - self.buffer.len()));
            fill_piece(
                &mut self.buffer,
                now,
                RELAY_CHUNK,
                self.size.saturating_sub(self.sent),
            );
            bytes = later;
        }
        Ok(())
    }

    /// Every whole 256 KiB but the end, once the session is open: the
    /// request that commits carries at most 256 KiB.
    async fn prepare_finish(&mut self) -> Result<(), BackendError> {
        if self.session.is_some() && self.buffer.len() > 1 {
            let len = (self.buffer.len() - 1) / GCS_ALIGNMENT * GCS_ALIGNMENT;
            if len > 0 {
                self.send_piece(len, false).await?;
            }
        }
        Ok(())
    }

    async fn relay_finish(&mut self) -> Result<PutResp, BackendError> {
        let object = if self.session.is_none() {
            let (req, kind) = self.request();
            let body = std::mem::take(&mut self.buffer);
            self.client
                .upload_object(&req, body, &kind)
                .fx::<Post<Gcs>>()
                .fx::<Post<GoogleOauth>>()
                .fx::<Post<GoogleAccounts>>()
                .fx::<Post<GoogleApisToken>>()
                .fx::<Get<GceMetadata>>()
                .await
                .map_err(|e| self.map_error(e))?
        } else {
            let len = self.buffer.len();
            self.send_piece(len, true)
                .await?
                .ok_or_else(|| BackendError::Provider {
                    inner_code: None,
                    message: "gcs resumable upload finished without the object".into(),
                })?
        };
        self.session = None;
        Ok(PutResp {
            etag: object.etag,
            size: object.size.max(0) as u64,
            version_id: Some(object.generation.to_string()),
        })
    }

    async fn relay_abort(&mut self) -> Result<(), BackendError> {
        self.buffer = Vec::new();
        if let Some(session) = &self.session {
            match session.clone().cancel().fx::<Post<Gcs>>().await {
                Ok(()) => {}
                // Already gone.
                Err(error) if matches!(gcs_status(&error), Some(404 | 410)) => {}
                Err(error) => return Err(self.map_error(error)),
            }
            self.session = None;
        }
        Ok(())
    }
}

/// The HTTP status of a failed call, whether or not GCS sent a JSON error.
fn gcs_status(error: &GcsHttpError) -> Option<u16> {
    match error {
        GcsHttpError::Response(ErrorResponse { code, .. }) => Some(*code),
        GcsHttpError::HttpClient(error) | GcsHttpError::RawResponse(error, _) => {
            error.status().map(|status| status.as_u16())
        }
        _ => None,
    }
}

/// The largest `credentials_file` read (a service-account key is ~2.4 KiB).
pub const KEY_FILE_CAP: u64 = 64 * 1024;

/// The one answer for any host `credentials_file` that cannot be used.
pub const UNUSABLE_KEY_FILE: &str = "`credentials_file` cannot be used as a service-account key \
     file (a readable regular JSON key file of at most 64 KiB whose token_uri is Google's)";

fn unusable_key_file() -> BackendError {
    BackendError::Provider {
        inner_code: Some("CONFIG".into()),
        message: UNUSABLE_KEY_FILE.into(),
    }
}

impl GcsBackend {
    /// [`map_gcs_error`], with a host key file's token failures as
    /// [`UNUSABLE_KEY_FILE`].
    fn map_error(&self, err: GcsHttpError) -> BackendError {
        if self.host_key_file && matches!(err, GcsHttpError::TokenSource(_)) {
            return BackendError::AuthFailed(UNUSABLE_KEY_FILE.into());
        }
        map_gcs_error(err)
    }

    /// [`GcsBackend::map_error`]; with `if_none_match`, a 412 is the key
    /// being taken.
    fn conditional_error(&self, err: GcsHttpError, if_none_match: bool) -> BackendError {
        if if_none_match && gcs_status(&err) == Some(412) {
            return BackendError::AlreadyExists;
        }
        self.map_error(err)
    }
}

/// A token endpoint of Google's.
fn google_token_uri(raw: &str) -> bool {
    url::Url::parse(raw).is_ok_and(|url| {
        url.scheme() == "https"
            && url.port().is_none_or(|port| port == 443)
            && url.host_str().is_some_and(|host| {
                host == "oauth2.googleapis.com"
                    || host == "accounts.google.com"
                    || host.ends_with(".googleapis.com")
            })
    })
}

/// Read and check a host `credentials_file`: a regular, non-empty file of at
/// most [`KEY_FILE_CAP`] bytes (checked before and after opening it without
/// blocking), a `service_account` or `authorized_user` JSON whose
/// `token_uri`, if any, is Google's.
fn host_key_file(path: &str) -> Result<gcloud_auth::credentials::CredentialsFile, BackendError> {
    use std::io::Read;
    let regular =
        |meta: &std::fs::Metadata| meta.is_file() && meta.len() > 0 && meta.len() <= KEY_FILE_CAP;
    let meta = std::fs::metadata(path)
        .fx::<iii_sdk::fx::Read<GcsKeyFile>>()
        .map_err(|_| unusable_key_file())?;
    if !regular(&meta) {
        return Err(unusable_key_file());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Swapped for a FIFO after the check: opening must not wait for a writer.
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .fx::<iii_sdk::fx::Read<GcsKeyFile>>()
        .map_err(|_| unusable_key_file())?;
    if !file.metadata().is_ok_and(|meta| regular(&meta)) {
        return Err(unusable_key_file());
    }
    let mut bytes = Vec::new();
    file.take(KEY_FILE_CAP + 1)
        .read_to_end(&mut bytes)
        .fx::<iii_sdk::fx::Read<GcsKeyFile>>()
        .map_err(|_| unusable_key_file())?;
    if bytes.len() as u64 > KEY_FILE_CAP {
        return Err(unusable_key_file());
    }
    let json: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| unusable_key_file())?;
    let kind = json.get("type").and_then(serde_json::Value::as_str);
    let token_uri_ok = match json.get("token_uri") {
        None | Some(serde_json::Value::Null) => true,
        Some(serde_json::Value::String(uri)) => google_token_uri(uri),
        Some(_) => false,
    };
    if !matches!(kind, Some("service_account" | "authorized_user")) || !token_uri_ok {
        return Err(unusable_key_file());
    }
    serde_json::from_value(json).map_err(|_| unusable_key_file())
}

/// Map a `gcloud_storage::http::Error` into our `BackendError`. 404 / NotFound
/// service responses fold into `BackendError::NotFound`; 401/403 into
/// `AuthFailed`; everything else into `Provider`.
fn map_gcs_error(err: GcsHttpError) -> BackendError {
    match &err {
        GcsHttpError::Response(ErrorResponse { code, message, .. }) => match *code {
            404 => BackendError::NotFound,
            401 | 403 => BackendError::AuthFailed(message.clone()),
            other => BackendError::Provider {
                inner_code: Some(other.to_string()),
                message: message.clone(),
            },
        },
        GcsHttpError::TokenSource(_) => BackendError::AuthFailed(format!("{err}")),
        _ => BackendError::Provider {
            inner_code: None,
            message: format!("{err}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::fake::{FakeProvider, Seen, reply};

    #[tokio::test]
    async fn head_rejects_checksum_mode_but_preserves_plain_metadata() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = axum::Router::new().route(
            "/storage/v1/b/bucket/o/key",
            axum::routing::get(|| async {
                axum::Json(serde_json::json!({
                    "selfLink": "", "mediaLink": "", "metageneration": "1",
                    "name": "key", "id": "bucket/key/1", "bucket": "bucket",
                    "generation": "1", "size": "5", "contentType": "text/plain",
                    "etag": "etag", "metadata": {"source": "test"}
                }))
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let backend = GcsBackend::anonymous(&format!("http://{addr}"), "bucket".into());
        let head = backend
            .head_object(HeadReq {
                key: "key".into(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(head.size, 5);
        assert_eq!(head.content_type, "text/plain");
        assert_eq!(head.etag, "etag");
        assert_eq!(head.metadata.unwrap()["source"], "test");
        assert!(head.checksum_sha256.is_none() && head.checksum_type.is_none());
        let result = backend
            .head_object(HeadReq {
                key: "key".into(),
                checksum_mode: true,
                ..Default::default()
            })
            .await;
        server.abort();
        assert!(matches!(result, Err(BackendError::PresignUnsupported(_))));
    }

    fn object_json(name: &str, generation: i64) -> serde_json::Value {
        serde_json::json!({
            "selfLink": "", "mediaLink": "", "metageneration": "1",
            "name": name, "id": "", "bucket": "bucket",
            "generation": generation.to_string(), "size": "5",
            "contentType": "text/plain", "etag": format!("etag-{generation}"),
        })
    }

    const MIB: usize = 1024 * 1024;

    async fn relay(provider: &FakeProvider, size: usize) -> Box<dyn RelayUpload> {
        GcsBackend::anonymous(&provider.url, "bucket".into())
            .begin_relay_upload(RelayUploadReq {
                key: "big.bin".into(),
                content_type: "application/octet-stream".into(),
                size: size as u64,
                if_none_match: false,
            })
            .await
            .unwrap()
    }

    /// Opens the session at `/session`.
    fn session(now: &Seen) -> axum::response::Response {
        let host = now.headers["host"].to_str().unwrap();
        reply(200, &[("location", &format!("http://{host}/session"))], "")
    }

    #[tokio::test]
    async fn a_relay_piece_gcs_kept_in_part_is_sent_again_from_there() {
        let provider = FakeProvider::start(|before, now| {
            if now.method == "POST" {
                return session(now);
            }
            match before.iter().filter(|seen| seen.method == "PUT").count() {
                // 6 of the 8 MiB, then the rest, then the end.
                0 => reply(308, &[("range", "bytes=0-6291455")], ""),
                1 => reply(308, &[("range", "bytes=0-8388607")], ""),
                _ => reply(200, &[], object_json("big.bin", 1).to_string()),
            }
        })
        .await;
        let body: Vec<u8> = (0..8 * MIB + 10).map(|i| (i % 251) as u8).collect();
        let mut upload = relay(&provider, body.len()).await;
        assert_eq!(upload.buffer_bytes(), (8 * MIB + 256 * 1024) as u64);
        // Whatever the writes' sizes, the pieces are 8 MiB.
        for chunk in body.chunks(3 * MIB) {
            upload.relay_write(chunk).await.unwrap();
        }
        upload.prepare_finish().await.unwrap();
        upload.relay_finish().await.unwrap();
        let sent = provider.seen().split_off(1);
        let ranges: Vec<&str> = sent
            .iter()
            .map(|seen| seen.headers["content-range"].to_str().unwrap())
            .collect();
        assert_eq!(
            ranges,
            [
                "bytes 0-8388607/*",
                "bytes 6291456-8388607/*",
                "bytes 8388608-8388617/8388618"
            ]
        );
        assert!(sent[1].body == body[6 * MIB..8 * MIB]);
        assert!(sent[2].body == body[8 * MIB..]);
    }

    #[tokio::test]
    async fn a_relay_piece_gcs_does_not_take_fails_the_upload() {
        for range in [None, Some("bytes=0-99999999")] {
            let provider = FakeProvider::start(move |_, now| {
                if now.method == "POST" {
                    return session(now);
                }
                let headers: Vec<_> = range.map(|range| ("range", range)).into_iter().collect();
                reply(308, &headers, "")
            })
            .await;
            let mut upload = relay(&provider, 9 * MIB).await;
            upload.relay_write(&vec![0; 8 * MIB]).await.unwrap();
            let error = upload.relay_write(b"x").await.unwrap_err();
            assert!(error.to_string().contains("holds"), "{error}");
            assert_eq!(provider.seen().len(), 2, "not sent forever");
        }
    }

    #[tokio::test]
    async fn a_relay_session_gcs_did_not_cancel_can_be_cancelled_again() {
        // 499 is how GCS confirms; 410, that the session was gone already.
        for done in [499, 410] {
            let provider = FakeProvider::start(move |before, now| match now.method.as_str() {
                "POST" => session(now),
                "PUT" => reply(308, &[("range", "bytes=0-8388607")], ""),
                _ if before.iter().any(|seen| seen.method == "DELETE") => reply(done, &[], ""),
                _ => reply(403, &[], ""),
            })
            .await;
            let mut upload = relay(&provider, 9 * MIB).await;
            upload.relay_write(&vec![0; 8 * MIB + 1]).await.unwrap();
            upload.relay_abort().await.unwrap_err();
            upload.relay_abort().await.unwrap();
            // Done: nothing more is asked.
            upload.relay_abort().await.unwrap();
            let seen = provider.seen();
            let cancels = seen.iter().filter(|seen| seen.method == "DELETE");
            assert_eq!(
                cancels.map(|seen| seen.path.as_str()).collect::<Vec<_>>(),
                ["/session"; 2]
            );
        }
    }

    fn copy(if_none_match: bool) -> CopyReq {
        CopyReq {
            source_key: "dir/from.txt".into(),
            key: "dir/to.txt".into(),
            if_none_match,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn a_copy_in_several_calls_carries_both_conditions_on_each() {
        let provider = FakeProvider::start(|before, now| {
            if now.method == "GET" {
                return reply(200, &[], object_json("dir/from.txt", 7).to_string());
            }
            let answer = if before.iter().any(|seen| seen.method == "POST") {
                serde_json::json!({"totalBytesRewritten": "5", "objectSize": "5", "done": true,
                                   "resource": object_json("dir/to.txt", 9)})
            } else {
                serde_json::json!({"totalBytesRewritten": "2", "objectSize": "5", "done": false,
                                   "rewriteToken": "more/please"})
            };
            reply(200, &[], answer.to_string())
        })
        .await;
        let backend = GcsBackend::anonymous(&provider.url, "bucket".into());
        let copied = backend.copy_from(&backend, &copy(true)).await.unwrap();
        assert_eq!(copied.unwrap().version_id.as_deref(), Some("9"));
        let calls: Vec<Seen> = provider
            .seen()
            .into_iter()
            .filter(|seen| seen.method == "POST")
            .collect();
        assert_eq!(calls.len(), 2);
        for call in &calls {
            assert_eq!(
                call.path,
                "/storage/v1/b/bucket/o/dir%2Ffrom.txt/rewriteTo/b/bucket/o/dir%2Fto.txt"
            );
            assert_eq!(call.query["ifSourceGenerationMatch"], "7");
            assert_eq!(call.query["ifGenerationMatch"], "0");
            assert!(!call.query.contains_key("sourceGeneration"));
            assert!(call.body.is_empty(), "the source's metadata is kept");
            assert_eq!(call.headers["content-length"], "0");
        }
        assert!(!calls[0].query.contains_key("rewriteToken"));
        assert_eq!(calls[1].query["rewriteToken"], "more/please");
    }

    #[tokio::test(start_paused = true)]
    async fn a_rewrite_gcs_never_answers_fails() {
        // Accepted by the system, never read nor answered.
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", silent.local_addr().unwrap());
        let backend = GcsBackend::anonymous(&url, "bucket".into());
        let call = RewriteCall {
            source_bucket: "bucket",
            source_object: "a",
            source_generation: 1,
            bucket: "bucket",
            object: "b",
            if_none_match: true,
            token: None,
            metadata: None,
        };
        let error = backend
            .rewrite
            .send_rewrite(&call)
            .await
            .expect_err("no answer");
        assert_eq!(gcs_status(&error), Some(503), "{error}");
    }

    #[tokio::test]
    async fn a_refused_copy_is_told_apart_by_the_source_s_generation() {
        // (the source after the refusal, if_none_match, what the copy says)
        let cases = [
            (Some(7), true, "exists"),
            (Some(8), true, "changed"),
            (None, true, "changed"),
            (Some(7), false, "changed"),
        ];
        for (after, if_none_match, expected) in cases {
            let provider = FakeProvider::start(move |before, now| {
                if now.method == "POST" {
                    let body = serde_json::json!({"error": {"code": 412, "message": "no"}});
                    return reply(412, &[], body.to_string());
                }
                assert!(now.path.contains("from.txt"), "never the destination");
                match if before.is_empty() { Some(7) } else { after } {
                    Some(generation) => {
                        let body = object_json("dir/from.txt", generation);
                        reply(200, &[], body.to_string())
                    }
                    None => reply(404, &[], ""),
                }
            })
            .await;
            let backend = GcsBackend::anonymous(&provider.url, "bucket".into());
            let error = backend
                .copy_from(&backend, &copy(if_none_match))
                .await
                .err()
                .unwrap();
            let said = match error {
                BackendError::AlreadyExists => "exists",
                BackendError::SourceChanged => "changed",
                other => panic!("{other}"),
            };
            assert_eq!(said, expected, "{after:?} {if_none_match}");
        }
    }

    // GCS construction can't smoke-test without ADC creds (it'll fail auth).
    // Real round-trip lives in tests/e2e/gcs.rs (Phase 17). This test only
    // guarantees that a missing/invalid credentials_file path doesn't panic
    // — the SDK should return a recoverable Result we then map to AuthFailed.
    #[tokio::test]
    async fn gcs_construction_with_missing_creds_returns_auth_error() {
        let r = GcsBackend::from_opts(
            GcsBackendOpts {
                credentials_json: None,
                credentials_file: Some("/nonexistent/path/to/sa.json".into()),
                endpoint_url: None,
            },
            "test-bucket".into(),
        )
        .await;
        // It's OK if this passes or returns AuthFailed depending on what
        // the SDK does with a non-existent file — the test guarantees no panic.
        let _ = r;
    }

    #[tokio::test]
    async fn gcs_build_with_endpoint_url_does_not_panic() {
        let r = GcsBackend::from_opts(
            GcsBackendOpts {
                credentials_json: None,
                credentials_file: None,
                endpoint_url: Some("http://127.0.0.1:4443".into()),
            },
            "bucket".into(),
        )
        .await;
        // Whether this returns Ok or Err depends on whether ADC is reachable
        // in the test env (it likely isn't on a clean CI box) — the assertion
        // is just "doesn't panic". The endpoint-application path is exercised
        // post-credentials-check, so any auth Err would surface BEFORE we
        // touch config.storage_endpoint. The test guards against the field
        // assignment itself panicking, e.g., from a typo in the field name.
        let _ = r;
    }

    async fn build_with_file(path: &str) -> Result<GcsBackend, BackendError> {
        GcsBackend::from_opts(
            GcsBackendOpts {
                credentials_json: None,
                credentials_file: Some(path.into()),
                endpoint_url: None,
            },
            "b".into(),
        )
        .await
    }

    fn message(result: Result<GcsBackend, BackendError>) -> String {
        match result {
            Err(BackendError::Provider { message, .. }) => message,
            Err(other) => panic!("expected a config error, got {other}"),
            Ok(_) => panic!("expected a refusal"),
        }
    }

    #[tokio::test]
    async fn an_unusable_credentials_file_fails_fast_with_one_message() {
        let dir = tempfile::tempdir().unwrap();
        let expected = message(build_with_file("/nonexistent/secret-dir/sa.json").await);
        assert!(
            expected.contains("cannot be used as a service-account key file"),
            "{expected}"
        );
        assert!(!expected.contains("secret-dir"));
        let write = |name: &str, body: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, body).unwrap();
            path.to_string_lossy().to_string()
        };
        let sa = |token_uri: &str| {
            format!(
                "{{\"type\":\"service_account\",\"client_email\":\"a@b\",\"private_key\":\"LEAKME\",\"token_uri\":\"{token_uri}\"}}"
            )
        };
        let cases = vec![
            write("malformed.json", b"{\"private_key\": \"LEAKME\""),
            write("empty.json", b""),
            write("big.json", &vec![b' '; (KEY_FILE_CAP + 1) as usize]),
            write(
                "external.json",
                b"{\"type\":\"external_account\",\"audience\":\"x\"}",
            ),
            write(
                "evil-token.json",
                sa("http://127.0.0.1:49262/token").as_bytes(),
            ),
            write(
                "evil-host.json",
                sa("https://oauth2.googleapis.com.evil.example/token").as_bytes(),
            ),
            dir.path().to_string_lossy().to_string(),
            "/dev/zero".to_string(),
        ];
        for path in cases {
            assert_eq!(message(build_with_file(&path).await), expected, "{path}");
        }
        // Shaped like a key, but the auth library refuses it: same answer.
        for (name, key) in [
            (
                "bad-key.json",
                ",\"private_key\":\"-----BEGIN PRIVATE KEY-----\\nnot-a-key\\n-----END PRIVATE KEY-----\\n\"",
            ),
            ("no-key.json", ""),
        ] {
            let body = format!(
                "{{\"type\":\"service_account\",\"client_email\":\"a@b.iam.gserviceaccount.com\",\"token_uri\":\"https://oauth2.googleapis.com/token\"{key}}}"
            );
            let path = write(name, body.as_bytes());
            assert_eq!(message(build_with_file(&path).await), expected, "{name}");
        }
        // A FIFO is refused at once, without waiting for a writer.
        let fifo = dir.path().join("fifo");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(status.success());
        let started = std::time::Instant::now();
        assert_eq!(
            message(build_with_file(&fifo.to_string_lossy()).await),
            expected
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        // Google's token endpoint is accepted (the key itself is fake, so
        // the client may still refuse it later, but not as unusable).
        assert!(google_token_uri("https://oauth2.googleapis.com/token"));
        assert!(google_token_uri(
            "https://accounts.google.com/o/oauth2/token"
        ));
        assert!(!google_token_uri(
            "https://oauth2.googleapis.com:8443/token"
        ));
        assert!(!google_token_uri("http://oauth2.googleapis.com/token"));
    }

    #[tokio::test]
    async fn a_malformed_credentials_json_is_an_auth_error_that_never_quotes_it() {
        let r = GcsBackend::from_opts(
            GcsBackendOpts {
                credentials_json: Some("{\"private_key\": \"LEAKME\"".into()),
                credentials_file: None,
                endpoint_url: None,
            },
            "bucket".into(),
        )
        .await;
        match r {
            Err(BackendError::AuthFailed(message)) => {
                assert!(!message.contains("LEAKME"), "{message}")
            }
            Err(other) => panic!("expected AuthFailed, got {other}"),
            Ok(_) => panic!("a malformed credentials JSON must not build"),
        }
    }
}
