//! AWS S3 backend.
//!
//! Used directly by `provider: s3` and reused by R2 (`backend/r2.rs`) by
//! varying endpoint URL and credentials.

use super::*;
use crate::material::Stage;
use aws_config::retry::RetryConfig;
use aws_config::{BehaviorVersion, Region};
use aws_credential_types::Credentials;
use aws_sdk_s3::Client;
use aws_sdk_s3::config::SharedCredentialsProvider;
use aws_sdk_s3::error::SdkError;
use aws_sdk_s3::presigning::PresigningConfig;
use aws_sdk_s3::primitives::ByteStream;
use aws_sdk_s3::types::{BucketLocationConstraint, CreateBucketConfiguration};
use aws_smithy_types::error::metadata::ProvideErrorMetadata;
use chrono::TimeZone;
use std::time::Duration;

pub struct S3Backend {
    client: Client,
    /// Underlying cloud bucket name.
    bucket: String,
    /// Provider tag for error envelopes — `"s3"`, `"r2"`, or `"local"`.
    provider_tag: &'static str,
    /// The `LocationConstraint` a CreateBucket sends: the region, except
    /// AWS's default `us-east-1` (which must be sent without one) and R2's
    /// `auto`.
    location_constraint: Option<String>,
    /// Two buckets with the same scope (provider, endpoint, region,
    /// addressing and access key) are reachable with one set of credentials,
    /// so one can `CopyObject` from the other.
    copy_scope: String,
    /// See [`Backend::source`].
    source: String,
    /// The part size of a server-side multipart copy ([`COPY_PART_SIZE`]).
    copy_part_size: u64,
    /// Whether DeleteObject honours `If-Match`, as probed (held while a
    /// probe runs, so concurrent moves wait for one probe).
    delete_if_match: tokio::sync::Mutex<DeleteProbe>,
}

/// What the worker knows about a bucket's DeleteObject and `If-Match`.
#[derive(Debug, Clone, Copy, Default)]
enum DeleteProbe {
    #[default]
    Unknown,
    Known(bool),
    /// The probe could not run (its object could not be written): moves use
    /// a HEAD until [`PROBE_RETRY`] has passed.
    Failed(std::time::Instant),
}

/// How long a probe that could not run is not tried again.
const PROBE_RETRY: std::time::Duration = std::time::Duration::from_secs(10 * 60);

impl DeleteProbe {
    /// The answer without probing, when there is one.
    fn cached(&self) -> Option<bool> {
        match self {
            Self::Known(known) => Some(*known),
            Self::Failed(at) if at.elapsed() < PROBE_RETRY => Some(false),
            _ => None,
        }
    }
}

pub struct S3BackendOpts<'a> {
    pub region: &'a str,
    /// `None` → defer to the AWS credential chain. `Some` → static.
    pub credentials: Option<S3StaticCreds>,
    /// `None` for AWS S3; `Some(url)` for R2/local/custom endpoints.
    pub endpoint_url: Option<String>,
    /// `true` for path-style addressing (MinIO, Ceph). `false` for virtual-host style (AWS, R2).
    pub force_path_style: bool,
    /// What to call this backend in error envelopes.
    pub provider_tag: &'static str,
    /// One attempt per call, no retries: for `storage::testBucket`, which
    /// must answer within its budget with the first failure.
    pub fast_fail: bool,
}

pub struct S3StaticCreds {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub session_token: Option<String>,
}

impl S3Backend {
    pub async fn build(opts: S3BackendOpts<'_>, bucket: String) -> Result<Self, BackendError> {
        let copy_scope = format!(
            "{}|{}|{}|{}|{}",
            opts.provider_tag,
            opts.endpoint_url.as_deref().unwrap_or(""),
            opts.region.trim(),
            opts.force_path_style,
            opts.credentials
                .as_ref()
                .map(|creds| creds.access_key_id.as_str())
                .unwrap_or("credential chain"),
        );
        // AWS's bucket names are one list for everybody (of a partition, which
        // the region tells), and R2's endpoint has the account in it.
        let source = super::source_name(
            opts.provider_tag,
            opts.endpoint_url.as_deref(),
            &[opts.region.trim(), &bucket],
        );
        let mut loader = aws_config::defaults(BehaviorVersion::latest())
            .region(Region::new(opts.region.to_string()));
        if let Some(creds) = opts.credentials {
            let static_creds = Credentials::new(
                creds.access_key_id,
                creds.secret_access_key,
                creds.session_token,
                None,
                "storage-static",
            );
            loader = loader.credentials_provider(SharedCredentialsProvider::new(static_creds));
        }
        if opts.fast_fail {
            loader = loader.retry_config(RetryConfig::standard().with_max_attempts(1));
        }
        let sdk_config = loader.load().await;
        let mut s3_config = aws_sdk_s3::config::Builder::from(&sdk_config);
        if let Some(url) = opts.endpoint_url {
            s3_config = s3_config.endpoint_url(url);
        }
        if opts.force_path_style {
            s3_config = s3_config.force_path_style(true);
        }
        let client = Client::from_conf(s3_config.build());
        let region = opts.region.trim();
        let location_constraint = (opts.provider_tag == "s3"
            && !region.is_empty()
            && !region.eq_ignore_ascii_case("us-east-1")
            && !region.eq_ignore_ascii_case("auto"))
        .then(|| region.to_string());
        Ok(Self {
            client,
            bucket,
            provider_tag: opts.provider_tag,
            location_constraint,
            copy_scope,
            source,
            copy_part_size: COPY_PART_SIZE,
            delete_if_match: tokio::sync::Mutex::new(DeleteProbe::Unknown),
        })
    }

    /// Copy in parts of `bytes` (at least 5 MiB) instead of
    /// [`COPY_PART_SIZE`], so tests can exercise a multipart copy of a few
    /// parts on a small object.
    #[doc(hidden)]
    pub fn with_copy_part_size(mut self, bytes: u64) -> Self {
        self.copy_part_size = bytes;
        self
    }

    /// The SDK client and the bucket, for tests that look at what the
    /// worker left in the bucket (object versions, raw listings).
    #[doc(hidden)]
    pub fn sdk(&self) -> (&aws_sdk_s3::Client, &str) {
        (&self.client, &self.bucket)
    }

    /// R2 implements no SHA-256 checksum on multipart parts.
    fn r2(&self) -> bool {
        self.provider_tag == "r2"
    }

    /// A ranged GET. The total size comes from `Content-Range`; a range
    /// that starts at (or past) the end answers 416, and a HEAD then tells
    /// an empty read at the end from an offset past it.
    async fn get_range(
        &self,
        key: String,
        version_id: Option<String>,
        range: ByteRange,
        cap: Option<u64>,
    ) -> Result<GetResp, BackendError> {
        if range.length == Some(0) {
            return self.empty_read(key, version_id, range).await;
        }
        let header = match range.length {
            Some(length) => format!(
                "bytes={}-{}",
                range.offset,
                range.offset.saturating_add(length - 1)
            ),
            None => format!("bytes={}-", range.offset),
        };
        let mut g = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(&key)
            .range(header);
        if let Some(v) = version_id.clone() {
            g = g.version_id(v);
        }
        let resp = match g.send().await {
            Ok(resp) => resp,
            Err(error) if status_of(&error) == Some(416) => {
                return self.empty_read(key, version_id, range).await;
            }
            Err(error) => return Err(map_s3_error(error)),
        };
        let content_length = resp.content_length.filter(|n| *n >= 0).map(|n| n as u64);
        // A server that ignored the Range header answers 200 with the whole
        // object (no Content-Range): its size is the content length.
        let partial = resp.content_range.as_deref().and_then(parse_content_range);
        let (served_start, size) = match partial {
            Some((start, total)) => (start, total),
            None => (
                0,
                content_length.ok_or_else(|| BackendError::Provider {
                    inner_code: None,
                    message: "GET response missing Content-Length and Content-Range".into(),
                })?,
            ),
        };
        let (start, end) = range.span(size)?;
        ByteRange::check_cap(start, end, cap)?;
        if partial.is_none() {
            // The whole object comes back; refuse to buffer more than the cap.
            ByteRange::check_cap(0, size, cap)?;
        }
        let last_modified = resp
            .last_modified
            .and_then(|dt| {
                chrono::Utc
                    .timestamp_opt(dt.secs(), dt.subsec_nanos())
                    .single()
            })
            .unwrap_or_else(Utc::now);
        let content_type = resp
            .content_type
            .clone()
            .unwrap_or_else(|| "application/octet-stream".to_string());
        let etag = resp.e_tag.clone().unwrap_or_default();
        let headers = Some(ObjectHeaders {
            cache_control: resp.cache_control.clone(),
            metadata: resp.metadata.clone().unwrap_or_default(),
        });
        let bytes = resp
            .body
            .collect()
            .await
            .map_err(|e| BackendError::Provider {
                inner_code: None,
                message: format!("read body: {e}"),
            })?
            .into_bytes();
        let from = (start - served_start.min(start)) as usize;
        let to = (from + (end - start) as usize).min(bytes.len());
        Ok(GetResp {
            body: bytes[from.min(to)..to].to_vec(),
            content_type,
            etag,
            last_modified,
            size,
            offset: start,
            headers,
        })
    }

    /// No bytes to read: the metadata, after checking the offset.
    async fn empty_read(
        &self,
        key: String,
        version_id: Option<String>,
        range: ByteRange,
    ) -> Result<GetResp, BackendError> {
        let head = self
            .head(HeadReq {
                key,
                version_id,
                checksum_mode: false,
            })
            .await?;
        let (start, _) = range.span(head.size)?;
        Ok(GetResp {
            body: Vec::new(),
            content_type: head.content_type,
            etag: head.etag,
            last_modified: head.last_modified,
            size: head.size,
            offset: start,
            headers: Some(ObjectHeaders {
                cache_control: head.cache_control,
                metadata: head.metadata.unwrap_or_default(),
            }),
        })
    }
}

/// Prefix an error's message with the operation that failed.
fn with_operation(operation: &str, error: BackendError) -> BackendError {
    match error {
        BackendError::AuthFailed(message) => {
            BackendError::AuthFailed(format!("{operation}: {message}"))
        }
        BackendError::Provider {
            inner_code,
            message,
        } => BackendError::Provider {
            inner_code,
            message: format!("{operation}: {message}"),
        },
        other => other,
    }
}

/// `bytes <start>-<end>/<total>` → `(start, total)`.
fn parse_content_range(value: &str) -> Option<(u64, u64)> {
    let rest = value.trim().strip_prefix("bytes")?.trim_start();
    let (span, total) = rest.split_once('/')?;
    let (start, _) = span.split_once('-')?;
    Some((start.trim().parse().ok()?, total.trim().parse().ok()?))
}

fn status_of<E>(error: &SdkError<E, aws_smithy_runtime_api::http::Response>) -> Option<u16> {
    match error {
        SdkError::ServiceError(svc) => Some(svc.raw().status().as_u16()),
        _ => None,
    }
}

/// A short, value-free description of an SDK failure: the service's code
/// and message, or the transport error's cause chain.
fn describe_sdk_error<E>(error: &SdkError<E, aws_smithy_runtime_api::http::Response>) -> String
where
    E: std::error::Error + ProvideErrorMetadata + Send + Sync + 'static,
{
    match error {
        SdkError::ServiceError(svc) => {
            let status = svc.raw().status().as_u16();
            let code = svc.err().code().unwrap_or("");
            let message = svc.err().message().unwrap_or("");
            match (code.is_empty(), message.is_empty()) {
                (false, false) => format!("HTTP {status} {code}: {message}"),
                (false, true) => format!("HTTP {status} {code}"),
                _ => format!("HTTP {status}"),
            }
        }
        other => error_chain(other),
    }
}

/// Whether the failure is the credential provider having nothing to sign
/// with (no keys and no AWS default chain on the engine host).
fn credentials_missing(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(e) = current {
        if e.downcast_ref::<aws_credential_types::provider::error::CredentialsError>()
            .is_some()
        {
            return true;
        }
        current = e.source();
    }
    false
}

/// Classify a failed probe request for `storage::testBucket`.
fn probe_failure<E>(error: SdkError<E, aws_smithy_runtime_api::http::Response>) -> ProbeFailure
where
    E: std::error::Error + ProvideErrorMetadata + Send + Sync + 'static,
{
    let message = describe_sdk_error(&error);
    if credentials_missing(&error) {
        return ProbeFailure::new(
            Stage::Auth,
            format!(
                "no credentials to sign with: set access_key_id and secret_access_key, or \
                 configure the AWS default credential chain on the engine host ({message})"
            ),
        );
    }
    match &error {
        SdkError::DispatchFailure(_) | SdkError::TimeoutError(_) | SdkError::ResponseError(_) => {
            ProbeFailure::new(Stage::Endpoint, message)
        }
        SdkError::ConstructionFailure(_) => ProbeFailure::new(Stage::Config, message),
        SdkError::ServiceError(svc) => {
            let status = svc.raw().status().as_u16();
            match svc.err().code().unwrap_or("") {
                "NoSuchBucket" => ProbeFailure::missing(message),
                "PermanentRedirect"
                | "AuthorizationHeaderMalformed"
                | "IllegalLocationConstraintException" => ProbeFailure::new(
                    Stage::Bucket,
                    format!(
                        "{message} (the bucket lives in another region or needs another endpoint)"
                    ),
                ),
                "AccessDenied" => ProbeFailure::new(
                    Stage::Auth,
                    format!(
                        "{message} (the key may not list this bucket; a key limited to some \
                         buckets is also denied a bucket that does not exist)"
                    ),
                ),
                "InvalidAccessKeyId"
                | "SignatureDoesNotMatch"
                | "ExpiredToken"
                | "InvalidToken"
                | "TokenRefreshRequired"
                | "InvalidSecurity"
                | "Unauthorized" => ProbeFailure::new(Stage::Auth, message),
                _ if status == 404 => ProbeFailure::missing(message),
                _ if status == 401 || status == 403 => ProbeFailure::new(Stage::Auth, message),
                _ if status == 301 => ProbeFailure::new(
                    Stage::Bucket,
                    format!(
                        "{message} (the bucket lives in another region or needs another endpoint)"
                    ),
                ),
                _ => ProbeFailure::new(Stage::List, message),
            }
        }
        _ => ProbeFailure::new(Stage::List, message),
    }
}

#[async_trait]
impl Backend for S3Backend {
    async fn head_bucket(&self) -> Result<(), BackendError> {
        self.client
            .head_bucket()
            .bucket(&self.bucket)
            .send()
            .await
            .map(|_| ())
            .map_err(map_s3_error)
    }

    async fn put(&self, req: PutReq) -> Result<PutResp, BackendError> {
        let body = ByteStream::from(req.body.clone());
        let size = req.body.len() as u64;
        let mut put = self
            .client
            .put_object()
            .bucket(&self.bucket)
            .key(&req.key)
            .body(body)
            .content_type(req.content_type);
        if let Some(cc) = req.cache_control {
            put = put.cache_control(cc);
        }
        for (k, v) in req.metadata {
            put = put.metadata(k, v);
        }
        if req.if_none_match {
            put = put.if_none_match("*");
        }
        let resp = put
            .send()
            .await
            .map_err(|error| conditional_error(error, req.if_none_match))?;
        Ok(PutResp {
            etag: resp.e_tag.unwrap_or_default(),
            size,
            version_id: resp.version_id,
        })
    }

    async fn get(&self, req: GetReq) -> Result<GetResp, BackendError> {
        if let Some(range) = req.range {
            return self
                .get_range(req.key, req.version_id, range, req.max_inline_bytes)
                .await;
        }
        let mut g = self.client.get_object().bucket(&self.bucket).key(&req.key);
        if let Some(v) = req.version_id {
            g = g.version_id(v);
        }
        let resp = g.send().await.map_err(map_s3_error)?;
        let last_modified = resp
            .last_modified
            .and_then(|dt| {
                chrono::Utc
                    .timestamp_opt(dt.secs(), dt.subsec_nanos())
                    .single()
            })
            .unwrap_or_else(Utc::now);
        let content_type = resp
            .content_type
            .clone()
            .unwrap_or_else(|| "application/octet-stream".to_string());
        let etag = resp.e_tag.clone().unwrap_or_default();
        let headers = Some(ObjectHeaders {
            cache_control: resp.cache_control.clone(),
            metadata: resp.metadata.clone().unwrap_or_default(),
        });
        // Reject BEFORE consuming the body stream — content_length comes back in
        // headers, so this avoids buffering an oversized object into worker memory.
        // When max_inline_bytes is set we MUST know the size up front; some
        // S3-compatible servers omit Content-Length on chunked transfers, and
        // letting the cap be 0 there would silently bypass the limit.
        let size = match resp.content_length {
            Some(n) if n >= 0 => n as u64,
            Some(_) | None => {
                if let Some(cap) = req.max_inline_bytes {
                    return Err(BackendError::Provider {
                        inner_code: None,
                        message: format!(
                            "GET response missing Content-Length; cannot enforce {cap}-byte cap. Use presignUrl for objects of unknown size.",
                        ),
                    });
                }
                0
            }
        };
        if let Some(cap) = req.max_inline_bytes
            && size > cap
        {
            return Err(BackendError::ObjectTooLarge {
                actual_size: size,
                cap,
            });
        }
        let body = resp
            .body
            .collect()
            .await
            .map_err(|e| BackendError::Provider {
                inner_code: None,
                message: format!("read body: {e}"),
            })?
            .into_bytes()
            .to_vec();
        Ok(GetResp {
            body,
            content_type,
            etag,
            last_modified,
            size,
            offset: 0,
            headers,
        })
    }

    async fn multipart_create(
        &self,
        req: &crate::handlers::multipart::CreateReq,
    ) -> Result<crate::handlers::multipart::CreateResp, BackendError> {
        use aws_sdk_s3::types::{ChecksumAlgorithm, ChecksumType};
        let r = self
            .client
            .create_multipart_upload()
            .bucket(&self.bucket)
            .key(&req.key)
            .content_type(&req.content_type)
            .set_metadata(Some(req.metadata.clone()))
            .set_checksum_algorithm((!self.r2()).then_some(ChecksumAlgorithm::Sha256))
            .set_checksum_type((!self.r2()).then_some(ChecksumType::Composite))
            .send()
            .await
            .map_err(map_s3_error)?;
        Ok(crate::handlers::multipart::CreateResp {
            upload_id: r
                .upload_id()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| multipart_invalid("missing upload id"))?
                .into(),
        })
    }
    async fn multipart_presign(
        &self,
        req: &crate::handlers::multipart::PresignReq,
    ) -> Result<crate::handlers::multipart::PresignResp, BackendError> {
        let cfg = PresigningConfig::expires_in(Duration::from_secs(req.expires_in_seconds))
            .map_err(|e| multipart_invalid(&e.to_string()))?;
        let size = i64::try_from(req.size).map_err(|_| multipart_invalid("invalid size"))?;
        let part = self
            .client
            .upload_part()
            .bucket(&self.bucket)
            .key(&req.key)
            .upload_id(&req.upload_id)
            .part_number(req.part_number as i32)
            .content_length(size);
        let signed = if self.r2() {
            // R2 answers 501 to x-amz-checksum-sha256 on UploadPart. It does
            // check the bytes against a signed SigV4 payload hash.
            use base64::{Engine, engine::general_purpose::STANDARD};
            let digest = STANDARD
                .decode(&req.checksum_sha256)
                .map(hex::encode)
                .map_err(|_| multipart_invalid("invalid checksum"))?;
            part.customize()
                .mutate_request(move |request| {
                    request
                        .headers_mut()
                        .insert("x-amz-content-sha256", digest.clone());
                })
                .presigned(cfg)
                .await
        } else {
            part.checksum_sha256(&req.checksum_sha256)
                .presigned(cfg)
                .await
        }
        .map_err(map_s3_error)?;
        let mut headers = HashMap::new();
        for (name, value) in signed.headers() {
            if !name.eq_ignore_ascii_case("host") && !name.eq_ignore_ascii_case("content-length") {
                headers.insert(name.to_string(), value.to_string());
            }
        }
        Ok(crate::handlers::multipart::PresignResp {
            url: signed.uri().to_string(),
            headers,
            expires_at: Utc::now() + chrono::Duration::seconds(req.expires_in_seconds as i64),
        })
    }
    async fn multipart_list(
        &self,
        req: &crate::handlers::multipart::Identity,
    ) -> Result<crate::handlers::multipart::ListResp, BackendError> {
        let mut parts = Vec::new();
        let mut marker = None;
        loop {
            let r = self
                .client
                .list_parts()
                .bucket(&self.bucket)
                .key(&req.key)
                .upload_id(&req.upload_id)
                .set_part_number_marker(marker.clone())
                .send()
                .await
                .map_err(map_s3_error)?;
            for p in r.parts() {
                let part_number = p
                    .part_number()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| multipart_invalid("missing part number"))?;
                let size = p
                    .size()
                    .and_then(|n| u64::try_from(n).ok())
                    .ok_or_else(|| multipart_invalid("missing part size"))?;
                parts.push(crate::handlers::multipart::ListedPart {
                    part_number,
                    size,
                    etag: p
                        .e_tag()
                        .ok_or_else(|| multipart_invalid("missing ETag"))?
                        .into(),
                    checksum_sha256: p.checksum_sha256().map(str::to_owned),
                });
            }
            if !r.is_truncated().unwrap_or(false) {
                break;
            }
            let next = r
                .next_part_number_marker()
                .ok_or_else(|| multipart_invalid("missing list marker"))?
                .to_string();
            if marker.as_ref() == Some(&next) {
                return Err(multipart_invalid("repeated list marker"));
            }
            marker = Some(next);
        }
        Ok(crate::handlers::multipart::ListResp { parts })
    }
    async fn multipart_complete(
        &self,
        req: &crate::handlers::multipart::CompleteReq,
    ) -> Result<crate::handlers::multipart::CompleteResp, BackendError> {
        use aws_sdk_s3::types::{CompletedMultipartUpload, CompletedPart};
        let parts = req
            .parts
            .iter()
            .map(|p| {
                CompletedPart::builder()
                    .part_number(p.part_number as i32)
                    .e_tag(&p.etag)
                    .set_checksum_sha256((!self.r2()).then(|| p.checksum_sha256.clone()))
                    .build()
            })
            .collect();
        let r = self
            .client
            .complete_multipart_upload()
            .bucket(&self.bucket)
            .key(&req.key)
            .upload_id(&req.upload_id)
            .if_none_match("*")
            .multipart_upload(
                CompletedMultipartUpload::builder()
                    .set_parts(Some(parts))
                    .build(),
            )
            .send()
            .await
            // Completion is always create-only; only a caller that asked for
            // it by name gets the refusal as `AlreadyExists`.
            .map_err(|error| conditional_error(error, req.if_none_match.is_some()))?;
        let etag = r
            .e_tag()
            .ok_or_else(|| multipart_invalid("missing completion ETag"))?
            .to_string();
        if self.r2() {
            return Ok(crate::handlers::multipart::CompleteResp {
                etag,
                checksum_sha256: None,
                checksum_type: None,
            });
        }
        let checksum = r
            .checksum_sha256()
            .ok_or_else(|| multipart_invalid("missing completion checksum"))?;
        composite_checksum(
            checksum,
            r.checksum_type().map(|v| v.as_str()),
            Some(req.parts.len()),
        )?;
        Ok(crate::handlers::multipart::CompleteResp {
            etag,
            checksum_sha256: Some(checksum.into()),
            checksum_type: Some("COMPOSITE".into()),
        })
    }
    async fn multipart_abort(
        &self,
        req: &crate::handlers::multipart::Identity,
    ) -> Result<(), BackendError> {
        match self
            .client
            .abort_multipart_upload()
            .bucket(&self.bucket)
            .key(&req.key)
            .upload_id(&req.upload_id)
            .send()
            .await
        {
            Ok(_) => Ok(()),
            Err(e) if e.as_service_error().and_then(|e| e.code()) == Some("NoSuchUpload") => Ok(()),
            Err(e) => Err(map_s3_error(e)),
        }
    }

    async fn head(&self, req: HeadReq) -> Result<HeadResp, BackendError> {
        let mut h = self.client.head_object().bucket(&self.bucket).key(&req.key);
        if let Some(v) = req.version_id {
            h = h.version_id(v);
        }
        if req.checksum_mode {
            h = h.checksum_mode(aws_sdk_s3::types::ChecksumMode::Enabled);
        }
        let resp = h.send().await.map_err(map_s3_error)?;
        let kind = resp.checksum_type.as_ref().map(|v| v.as_str());
        let checksum_type = if resp
            .checksum_sha256
            .as_deref()
            .is_some_and(|v| composite_checksum(v, kind, None).is_ok())
        {
            Some("COMPOSITE".to_string())
        } else {
            kind.map(str::to_string)
        };
        let last_modified = resp
            .last_modified
            .and_then(|dt| {
                chrono::Utc
                    .timestamp_opt(dt.secs(), dt.subsec_nanos())
                    .single()
            })
            .unwrap_or_else(Utc::now);
        let content_type = resp
            .content_type
            .unwrap_or_else(|| "application/octet-stream".to_string());
        let etag = resp.e_tag.unwrap_or_default();
        // S3's own keys take no right; those of KMS do, and so may a kind
        // that is not known here.
        let may_need_key = resp
            .server_side_encryption
            .is_some_and(|kind| kind != aws_sdk_s3::types::ServerSideEncryption::Aes256);
        let size = match resp.content_length {
            Some(n) if n >= 0 => n as u64,
            _ => 0,
        };
        Ok(HeadResp {
            metadata: resp.metadata.clone(),
            checksum_sha256: resp.checksum_sha256.clone(),
            checksum_type,
            content_type,
            cache_control: resp.cache_control,
            etag,
            last_modified,
            size,
            may_need_key,
        })
    }

    async fn delete(&self, req: DeleteReq) -> Result<DeleteResp, BackendError> {
        let mut d = self
            .client
            .delete_object()
            .bucket(&self.bucket)
            .key(&req.key);
        if let Some(v) = req.version_id {
            d = d.version_id(v);
        }
        match d.send().await {
            Ok(_) => Ok(DeleteResp { deleted: true }),
            Err(e) => match map_s3_error(e) {
                BackendError::NotFound => Ok(DeleteResp { deleted: false }),
                other => Err(other),
            },
        }
    }

    async fn list(&self, req: ListReq) -> Result<ListResp, BackendError> {
        let mut list = self
            .client
            .list_objects_v2()
            .bucket(&self.bucket)
            .prefix(req.prefix)
            .max_keys(req.limit.min(1_000) as i32);
        if let Some(delimiter) = req.delimiter {
            list = list.delimiter(delimiter);
        }
        if let Some(cursor) = req.cursor {
            list = list.continuation_token(cursor);
        }
        let resp = list.send().await.map_err(map_s3_error)?;
        let objects = resp
            .contents()
            .iter()
            .filter_map(|object| {
                let key = object.key()?.to_string();
                let last_modified = object
                    .last_modified()
                    .and_then(|dt| {
                        chrono::Utc
                            .timestamp_opt(dt.secs(), dt.subsec_nanos())
                            .single()
                    })
                    .unwrap_or_else(Utc::now);
                Some(ObjectSummary {
                    key,
                    etag: object.e_tag().unwrap_or_default().to_string(),
                    size: object.size().unwrap_or_default().max(0) as u64,
                    last_modified,
                    // S3 list_objects_v2 does not include Content-Type.
                    content_type: None,
                })
            })
            .collect();
        let common_prefixes = resp
            .common_prefixes()
            .iter()
            .filter_map(|prefix| prefix.prefix().map(str::to_string))
            .collect();
        Ok(ListResp {
            objects,
            common_prefixes,
            next_cursor: resp.next_continuation_token,
        })
    }

    async fn presign(&self, req: PresignReq) -> Result<PresignResp, BackendError> {
        let cfg = PresigningConfig::expires_in(Duration::from_secs(req.expires_in_seconds))
            .map_err(|e| BackendError::Provider {
                inner_code: None,
                message: format!("presign config: {e}"),
            })?;
        let presigned = match req.method {
            PresignMethod::Get => {
                let mut get = self.client.get_object().bucket(&self.bucket).key(&req.key);
                if let Some(cd) = req.response_content_disposition {
                    get = get.response_content_disposition(cd);
                }
                if let Some(ct) = req.response_content_type {
                    get = get.response_content_type(ct);
                }
                get.presigned(cfg).await.map_err(map_s3_error)?
            }
            PresignMethod::Put => {
                let mut put = self.client.put_object().bucket(&self.bucket).key(&req.key);
                if let Some(ct) = &req.content_type {
                    put = put.content_type(ct);
                }
                if req.if_none_match {
                    put = put.if_none_match("*");
                }
                put.presigned(cfg).await.map_err(map_s3_error)?
            }
        };
        let mut headers = HashMap::new();
        if matches!(req.method, PresignMethod::Put) {
            for (name, value) in presigned.headers() {
                if !name.eq_ignore_ascii_case("host")
                    && !name.eq_ignore_ascii_case("content-length")
                {
                    headers.insert(signed_header_name(name), value.to_string());
                }
            }
        }
        let url = presigned.uri().to_string();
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
        let Some(source) = source.as_any().downcast_ref::<S3Backend>() else {
            return Ok(None);
        };
        if source.copy_scope != self.copy_scope {
            return Ok(None);
        }
        // The CopyObject answer carries no size, and REPLACE needs the
        // source's content type and metadata: read them, and pin the copy to
        // the object they describe.
        let from = source.copy_source_head(&req.source_key).await?;
        let headers = if req.keeps_headers() {
            from.headers()
        } else {
            CopyHeaders {
                content_type: Some(
                    req.content_type
                        .clone()
                        .unwrap_or_else(|| from.content_type.clone()),
                ),
                cache_control: req.cache_control.clone(),
                metadata: req
                    .metadata
                    .clone()
                    .unwrap_or_else(|| from.metadata.clone()),
                ..Default::default()
            }
        };
        if req.if_none_match || from.size > COPY_OBJECT_MAX {
            let (etag, version_id) = self
                .multipart_copy(
                    source,
                    &req.source_key,
                    &req.key,
                    &from,
                    &headers,
                    req.if_none_match,
                )
                .await?;
            return Ok(Some(CopyResp {
                etag,
                size: from.size,
                version_id,
            }));
        }
        let mut copy = self
            .client
            .copy_object()
            .bucket(&self.bucket)
            .key(&req.key)
            .copy_source(copy_source(&source.bucket, &req.source_key));
        if !from.etag.is_empty() {
            copy = copy.copy_source_if_match(&from.etag);
        }
        if !req.keeps_headers() {
            copy = copy
                .metadata_directive(aws_sdk_s3::types::MetadataDirective::Replace)
                .set_content_type(headers.content_type.clone())
                .set_cache_control(headers.cache_control.clone())
                .set_metadata(Some(headers.metadata.clone()));
        }
        let resp = match copy.send().await {
            Ok(resp) => resp,
            Err(error) if precondition_failed(&error) => return Err(super::source_changed()),
            Err(error) => return Err(map_s3_error(error)),
        };
        let etag = resp
            .copy_object_result
            .and_then(|result| result.e_tag)
            .unwrap_or(from.etag);
        Ok(Some(CopyResp {
            etag,
            size: from.size,
            version_id: resp.version_id,
        }))
    }

    /// A copy pinned to the source's ETag, then the source removed only
    /// while it is still that version. A create-only move (and one over
    /// CopyObject's 5 GiB) copies with a server-side multipart copy whose
    /// completion carries the condition.
    async fn move_object(&self, req: &MoveReq) -> Result<Option<MoveResp>, BackendError> {
        if req.source_key == req.key {
            return Err(same_key());
        }
        let from = self.copy_source_head(&req.source_key).await?;
        let (etag, version_id) = if req.if_none_match || from.size > COPY_OBJECT_MAX {
            self.multipart_copy(
                self,
                &req.source_key,
                &req.key,
                &from,
                &from.headers(),
                req.if_none_match,
            )
            .await?
        } else {
            let mut copy = self
                .client
                .copy_object()
                .bucket(&self.bucket)
                .key(&req.key)
                .copy_source(copy_source(&self.bucket, &req.source_key));
            if !from.etag.is_empty() {
                copy = copy.copy_source_if_match(&from.etag);
            }
            let resp = match copy.send().await {
                Ok(resp) => resp,
                Err(error) if precondition_failed(&error) => return Err(super::source_changed()),
                Err(error) => return Err(map_s3_error(error)),
            };
            (
                resp.copy_object_result
                    .and_then(|result| result.e_tag)
                    .unwrap_or_else(|| from.etag.clone()),
                resp.version_id,
            )
        };
        let source = self.remove_if_unchanged(&req.source_key, &from).await;
        Ok(Some(MoveResp {
            etag,
            size: from.size,
            version_id,
            source,
        }))
    }

    async fn delete_many(&self, keys: &[String]) -> Result<Vec<DeleteOutcome>, BackendError> {
        use aws_sdk_s3::types::{Delete, ObjectIdentifier};
        let objects = keys
            .iter()
            .map(|key| ObjectIdentifier::builder().key(key).build())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| BackendError::Provider {
                inner_code: None,
                message: format!("delete objects: {error}"),
            })?;
        let delete = Delete::builder()
            .set_objects(Some(objects))
            .quiet(false)
            .build()
            .map_err(|error| BackendError::Provider {
                inner_code: None,
                message: format!("delete objects: {error}"),
            })?;
        let resp = self
            .client
            .delete_objects()
            .bucket(&self.bucket)
            .delete(delete)
            .customize()
            // AWS takes the SDK's CRC32 for the required body checksum;
            // S3-compatible stores (MinIO) still require Content-MD5.
            .mutate_request(|request| {
                if let Some(body) = request.body().bytes() {
                    use base64::Engine as _;
                    use md5::Digest as _;
                    let digest = md5::Md5::digest(body);
                    let value = base64::engine::general_purpose::STANDARD.encode(digest);
                    request.headers_mut().insert("Content-MD5", value);
                }
            })
            .send()
            .await
            .map_err(map_s3_error)?;
        let deleted: std::collections::HashSet<&str> = resp
            .deleted()
            .iter()
            .filter_map(|done| done.key())
            .collect();
        let errors: HashMap<&str, (Option<&str>, &str)> = resp
            .errors()
            .iter()
            .filter_map(|error| {
                Some((
                    error.key()?,
                    (error.code(), error.message().unwrap_or_default()),
                ))
            })
            .collect();
        Ok(keys
            .iter()
            .map(|key| {
                let result = match errors.get(key.as_str()) {
                    Some((Some("AccessDenied"), message)) => {
                        Err(BackendError::AuthFailed(message.to_string()))
                    }
                    Some((code, message)) => Err(BackendError::Provider {
                        inner_code: code.map(str::to_string),
                        message: message.to_string(),
                    }),
                    None if deleted.contains(key.as_str()) => Ok(true),
                    None => Err(BackendError::Provider {
                        inner_code: None,
                        message: "the provider did not report this key".into(),
                    }),
                };
                DeleteOutcome {
                    key: key.clone(),
                    result,
                }
            })
            .collect())
    }

    async fn begin_relay_upload(
        &self,
        req: RelayUploadReq,
    ) -> Result<Box<dyn RelayUpload>, BackendError> {
        let part_size = relay_part_size(req.size).ok_or(BackendError::ObjectTooLarge {
            actual_size: req.size,
            cap: RELAY_MAX,
        })?;
        Ok(Box::new(S3RelayUpload {
            client: self.client.clone(),
            bucket: self.bucket.clone(),
            part_size,
            declared: req.size,
            key: req.key,
            content_type: req.content_type,
            if_none_match: req.if_none_match,
            buffer: Vec::new(),
            upload_id: None,
            parts: Vec::new(),
            size: 0,
        }))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn provider(&self) -> &'static str {
        self.provider_tag
    }

    fn source(&self) -> String {
        self.source.clone()
    }

    async fn probe(&self) -> Result<(), ProbeFailure> {
        self.client
            .list_objects_v2()
            .bucket(&self.bucket)
            .delimiter("/")
            .max_keys(1)
            .send()
            .await
            .map(|_| ())
            .map_err(probe_failure)
    }

    async fn ensure_bucket(&self) -> Result<bool, BackendError> {
        match self.client.head_bucket().bucket(&self.bucket).send().await {
            Ok(_) => return Ok(false),
            // A HEAD answer has no body, so no error code: say what a
            // status means.
            Err(error) => match status_of(&error) {
                Some(404) => {}
                Some(401 | 403) => {
                    return Err(BackendError::AuthFailed(format!(
                        "HeadBucket: HTTP {} (the key may not read this bucket, or another \
                         account owns the name)",
                        status_of(&error).unwrap_or(403)
                    )));
                }
                Some(301) => {
                    return Err(BackendError::Provider {
                        inner_code: Some("PermanentRedirect".into()),
                        message: "HeadBucket: HTTP 301 (the bucket lives in another region or \
                                  needs another endpoint)"
                            .into(),
                    });
                }
                _ => return Err(with_operation("HeadBucket", map_s3_error(error))),
            },
        }
        let mut create = self.client.create_bucket().bucket(&self.bucket);
        if let Some(region) = &self.location_constraint {
            create = create.create_bucket_configuration(
                CreateBucketConfiguration::builder()
                    .location_constraint(BucketLocationConstraint::from(region.as_str()))
                    .build(),
            );
        }
        match create.send().await {
            Ok(_) => Ok(true),
            Err(error) => {
                let code = error
                    .as_service_error()
                    .and_then(ProvideErrorMetadata::code)
                    .unwrap_or("")
                    .to_string();
                let message = describe_sdk_error(&error);
                match code.as_str() {
                    "BucketAlreadyOwnedByYou" => Ok(false),
                    "BucketAlreadyExists" => Err(BackendError::Provider {
                        inner_code: Some(code.clone()),
                        message: format!(
                            "CreateBucket: {message} (another account owns this name; pick \
                             another provider-side bucket)"
                        ),
                    }),
                    "AccessDenied" => Err(BackendError::AuthFailed(format!(
                        "CreateBucket: {message} (the key may not create buckets)"
                    ))),
                    _ => Err(with_operation("CreateBucket", map_s3_error(error))),
                }
            }
        }
    }
}

/// Map an aws-sdk-s3 SdkError into a BackendError. NoSuchKey/NotFound responses
/// fold into BackendError::NotFound; auth issues into AuthFailed; everything
/// else surfaces with a stable code in `inner_code`.
/// CopyObject copies at most 5 GiB in one request.
const COPY_OBJECT_MAX: u64 = 5 * 1024 * 1024 * 1024;

/// The smallest part a relay upload sends to S3 (every part but the last
/// must be at least 5 MiB).
const RELAY_PART_MIN: usize = 8 * 1024 * 1024;

/// The largest part a relay upload buffers: what one session may hold in
/// memory, whatever size it declares.
const RELAY_PART_MAX: usize = 64 * 1024 * 1024;

/// The largest relay upload to S3/R2: 10,000 parts of [`RELAY_PART_MAX`]
/// (625 GiB). A larger object goes through a signed PUT or the multipart
/// controls.
pub const RELAY_MAX: u64 = 10_000 * RELAY_PART_MAX as u64;

/// A relay upload's part size: [`RELAY_PART_MIN`], or more for an object
/// that would otherwise need over 10,000 parts, in whole MiB; `None` past
/// [`RELAY_MAX`].
fn relay_part_size(size: u64) -> Option<usize> {
    const MIB: u64 = 1024 * 1024;
    let needed = size.div_ceil(10_000).div_ceil(MIB) * MIB;
    (needed <= RELAY_PART_MAX as u64).then(|| (needed as usize).max(RELAY_PART_MIN))
}

/// A relay upload to S3/R2: one PutObject when everything fits in the first
/// part, else a multipart upload whose parts are buffered to the part size.
struct S3RelayUpload {
    client: Client,
    bucket: String,
    key: String,
    content_type: String,
    if_none_match: bool,
    part_size: usize,
    /// The size `storage::uploadStart` declared.
    declared: u64,
    buffer: Vec<u8>,
    upload_id: Option<String>,
    parts: Vec<aws_sdk_s3::types::CompletedPart>,
    size: u64,
}

impl S3RelayUpload {
    async fn send_part(&mut self) -> Result<(), BackendError> {
        let upload_id = match &self.upload_id {
            Some(id) => id.clone(),
            None => {
                let created = self
                    .client
                    .create_multipart_upload()
                    .bucket(&self.bucket)
                    .key(&self.key)
                    .content_type(&self.content_type)
                    .send()
                    .await
                    .map_err(map_s3_error)?;
                let id = created
                    .upload_id()
                    .filter(|id| !id.is_empty())
                    .ok_or_else(|| multipart_invalid("missing upload id"))?
                    .to_string();
                self.upload_id = Some(id.clone());
                id
            }
        };
        let number = self.parts.len() as i32 + 1;
        // The part leaves with the buffer's allocation; the next write
        // reserves a new one.
        let body = std::mem::take(&mut self.buffer);
        let sent = self
            .client
            .upload_part()
            .bucket(&self.bucket)
            .key(&self.key)
            .upload_id(upload_id)
            .part_number(number)
            .body(ByteStream::from(body))
            .send()
            .await
            .map_err(map_s3_error)?;
        self.parts.push(
            aws_sdk_s3::types::CompletedPart::builder()
                .part_number(number)
                .e_tag(sent.e_tag().unwrap_or_default())
                .build(),
        );
        Ok(())
    }
}

#[async_trait]
impl RelayUpload for S3RelayUpload {
    /// A part (the whole object, when it is smaller).
    fn buffer_bytes(&self) -> u64 {
        self.declared.min(self.part_size as u64)
    }

    /// Every part but the last is exactly `part_size` bytes: R2 refuses to
    /// complete an upload whose other parts differ in size.
    async fn write(&mut self, mut bytes: &[u8]) -> Result<(), BackendError> {
        while !bytes.is_empty() {
            let (now, later) = bytes.split_at(bytes.len().min(self.part_size - self.buffer.len()));
            let sent = self.size - self.buffer.len() as u64;
            fill_piece(
                &mut self.buffer,
                now,
                self.part_size,
                self.declared.saturating_sub(sent),
            );
            self.size += now.len() as u64;
            bytes = later;
            if self.buffer.len() == self.part_size {
                self.send_part().await?;
            }
        }
        Ok(())
    }

    /// The last part, when the upload is a multipart one: what is left is
    /// CompleteMultipartUpload.
    async fn prepare_finish(&mut self) -> Result<(), BackendError> {
        if self.upload_id.is_some() && !self.buffer.is_empty() {
            self.send_part().await?;
        }
        Ok(())
    }

    async fn finish(&mut self) -> Result<PutResp, BackendError> {
        let if_none_match = self.if_none_match;
        let Some(upload_id) = self.upload_id.clone() else {
            let mut put = self
                .client
                .put_object()
                .bucket(&self.bucket)
                .key(&self.key)
                .content_type(&self.content_type)
                .body(ByteStream::from(std::mem::take(&mut self.buffer)));
            if self.if_none_match {
                put = put.if_none_match("*");
            }
            let resp = put
                .send()
                .await
                .map_err(|error| conditional_error(error, if_none_match))?;
            return Ok(PutResp {
                etag: resp.e_tag.unwrap_or_default(),
                size: self.size,
                version_id: resp.version_id,
            });
        };
        if !self.buffer.is_empty() {
            self.send_part().await?;
        }
        let mut complete = self
            .client
            .complete_multipart_upload()
            .bucket(&self.bucket)
            .key(&self.key)
            .upload_id(&upload_id)
            .multipart_upload(
                aws_sdk_s3::types::CompletedMultipartUpload::builder()
                    .set_parts(Some(self.parts.clone()))
                    .build(),
            );
        if self.if_none_match {
            complete = complete.if_none_match("*");
        }
        let resp = complete
            .send()
            .await
            .map_err(|error| conditional_error(error, if_none_match))?;
        self.upload_id = None;
        Ok(PutResp {
            etag: resp.e_tag.unwrap_or_default(),
            size: self.size,
            version_id: resp.version_id,
        })
    }

    async fn abort(&mut self) -> Result<(), BackendError> {
        self.buffer = Vec::new();
        self.parts = Vec::new();
        if let Some(upload_id) = &self.upload_id {
            let answer = self
                .client
                .abort_multipart_upload()
                .bucket(&self.bucket)
                .key(&self.key)
                .upload_id(upload_id)
                .send()
                .await;
            match answer {
                Ok(_) => {}
                // Already gone: completed, aborted by a call whose answer was
                // lost, or deleted with its bucket.
                Err(error)
                    if error
                        .raw_response()
                        .is_some_and(|r| r.status().as_u16() == 404) => {}
                Err(error) => return Err(map_s3_error(error)),
            }
            self.upload_id = None;
        }
        Ok(())
    }
}

impl S3Backend {
    /// Read a copy's source: what pins the copy (its ETag) and the headers
    /// the copy keeps.
    async fn copy_source_head(&self, key: &str) -> Result<CopySource, BackendError> {
        let resp = self
            .client
            .head_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
            .map_err(map_s3_error)?;
        Ok(CopySource {
            etag: resp.e_tag.unwrap_or_default(),
            version_id: resp.version_id,
            size: resp.content_length.unwrap_or(0).max(0) as u64,
            content_type: resp
                .content_type
                .unwrap_or_else(|| "application/octet-stream".to_string()),
            cache_control: resp.cache_control,
            content_disposition: resp.content_disposition,
            content_encoding: resp.content_encoding,
            content_language: resp.content_language,
            metadata: resp.metadata.unwrap_or_default(),
        })
    }

    /// Copy `source_key` of `source` to `key` server-side, part by part
    /// (UploadPartCopy, each part pinned to the source's ETag), and commit
    /// with CompleteMultipartUpload, which carries `If-None-Match: *` when
    /// asked: S3, R2 and MinIO refuse it on a taken key at commit, where
    /// MinIO ignores the header on CopyObject. Any size up to 5 TiB. The
    /// upload is aborted on any failure. Returns the ETag and version.
    async fn multipart_copy(
        &self,
        source: &S3Backend,
        source_key: &str,
        key: &str,
        from: &CopySource,
        headers: &CopyHeaders,
        if_none_match: bool,
    ) -> Result<(String, Option<String>), BackendError> {
        if from.size == 0 {
            // No byte to copy part by part: an empty conditional PutObject.
            // The HEAD that said the source is empty read all there is of
            // it, so this copies the source as it was then and no replacement
            // of it can mix in: there is no `SOURCE_CHANGED` to answer (and
            // none to undo, which could remove another writer's object). A
            // move still leaves a source replaced since in place.
            let mut put = self
                .client
                .put_object()
                .bucket(&self.bucket)
                .key(key)
                .body(ByteStream::from(Vec::new()))
                .set_content_type(headers.content_type.clone())
                .set_cache_control(headers.cache_control.clone())
                .set_content_disposition(headers.content_disposition.clone())
                .set_content_encoding(headers.content_encoding.clone())
                .set_content_language(headers.content_language.clone())
                .set_metadata(Some(headers.metadata.clone()));
            if if_none_match {
                put = put.if_none_match("*");
            }
            let resp = put
                .send()
                .await
                .map_err(|error| conditional_error(error, if_none_match))?;
            return Ok((resp.e_tag.unwrap_or_default(), resp.version_id));
        }
        let created = self
            .client
            .create_multipart_upload()
            .bucket(&self.bucket)
            .key(key)
            .set_content_type(headers.content_type.clone())
            .set_cache_control(headers.cache_control.clone())
            .set_content_disposition(headers.content_disposition.clone())
            .set_content_encoding(headers.content_encoding.clone())
            .set_content_language(headers.content_language.clone())
            .set_metadata(Some(headers.metadata.clone()))
            .send()
            .await
            .map_err(map_s3_error)?;
        let upload_id = created
            .upload_id()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| multipart_invalid("missing upload id"))?
            .to_string();
        let copied = self
            .copy_parts(source, source_key, key, &upload_id, from, if_none_match)
            .await;
        if copied.is_err()
            && let Err(error) = self
                .client
                .abort_multipart_upload()
                .bucket(&self.bucket)
                .key(key)
                .upload_id(&upload_id)
                .send()
                .await
        {
            tracing::warn!(error = %describe_sdk_error(&error), "abort multipart copy");
        }
        copied
    }

    async fn copy_parts(
        &self,
        source: &S3Backend,
        source_key: &str,
        key: &str,
        upload_id: &str,
        from: &CopySource,
        if_none_match: bool,
    ) -> Result<(String, Option<String>), BackendError> {
        use aws_sdk_s3::types::{CompletedMultipartUpload, CompletedPart};
        use futures_util::{StreamExt, TryStreamExt};
        let ranges = copy_ranges(from.size, self.copy_part_size);
        let whole = ranges.len() == 1;
        let parts: Vec<CompletedPart> = futures_util::stream::iter(ranges.into_iter().enumerate())
            .map(|(index, (start, end))| async move {
                let number = index as i32 + 1;
                let mut part = self
                    .client
                    .upload_part_copy()
                    .bucket(&self.bucket)
                    .key(key)
                    .upload_id(upload_id)
                    .part_number(number)
                    .copy_source(copy_source(&source.bucket, source_key));
                if !whole {
                    part = part.copy_source_range(format!("bytes={start}-{end}"));
                }
                if !from.etag.is_empty() {
                    part = part.copy_source_if_match(&from.etag);
                }
                let copied = part.send().await.map_err(|error| {
                    if precondition_failed(&error) {
                        super::source_changed()
                    } else {
                        map_s3_error(error)
                    }
                })?;
                let etag = copied
                    .copy_part_result
                    .and_then(|result| result.e_tag)
                    .filter(|etag| !etag.is_empty())
                    .ok_or_else(|| multipart_invalid("UploadPartCopy returned no ETag"))?;
                Ok::<_, BackendError>(
                    CompletedPart::builder()
                        .part_number(number)
                        .e_tag(etag)
                        .build(),
                )
            })
            .buffered(COPY_PART_CONCURRENCY)
            .try_collect()
            .await?;
        let mut complete = self
            .client
            .complete_multipart_upload()
            .bucket(&self.bucket)
            .key(key)
            .upload_id(upload_id)
            .multipart_upload(
                CompletedMultipartUpload::builder()
                    .set_parts(Some(parts))
                    .build(),
            );
        if if_none_match {
            complete = complete.if_none_match("*");
        }
        let resp = complete
            .send()
            .await
            .map_err(|error| conditional_error(error, if_none_match))?;
        Ok((resp.e_tag.unwrap_or_default(), resp.version_id))
    }

    /// Remove a moved object's source while it is still the object `from`
    /// describes.
    ///
    /// A HEAD compares the ETag and, on a versioned bucket, the version id
    /// first. Where the provider honours `If-Match` on DeleteObject (probed
    /// once per bucket), the delete carries the ETag and that check is
    /// atomic; elsewhere (MinIO) the delete follows the HEAD unconditionally
    /// and the answer says so (`SourceCheck::Head`). No provider takes a
    /// version in the condition: an overwrite with the same bytes between the
    /// HEAD and the delete goes behind the delete marker, as a noncurrent
    /// version.
    async fn remove_if_unchanged(&self, key: &str, from: &CopySource) -> SourceRemoval {
        let conditional = !from.etag.is_empty() && self.delete_honours_if_match().await;
        let check = if conditional {
            SourceCheck::Conditional
        } else {
            SourceCheck::Head
        };
        match self.copy_source_head(key).await {
            Ok(current)
                if (&current.etag, &current.version_id) != (&from.etag, &from.version_id) =>
            {
                return SourceRemoval::changed(check);
            }
            Ok(_) => {}
            Err(BackendError::NotFound) => return SourceRemoval::deleted(check),
            Err(error) => return SourceRemoval::failed(check, error),
        }
        let mut delete = self.client.delete_object().bucket(&self.bucket).key(key);
        if conditional {
            delete = delete.if_match(&from.etag);
        }
        match delete.send().await {
            Ok(_) => SourceRemoval::deleted(check),
            Err(error) if conditional && precondition_failed(&error) => {
                SourceRemoval::changed(check)
            }
            Err(error) if status_of(&error) == Some(404) => SourceRemoval::deleted(check),
            Err(error) => SourceRemoval::failed(check, map_s3_error(error)),
        }
    }

    /// Whether this bucket's DeleteObject refuses a wrong `If-Match` with
    /// 412 (AWS S3 does; MinIO ignores the header and deletes). Probed once
    /// with a throwaway object under `.iii-storage/probe/`; a probe that
    /// cannot run counts as "no" for [`PROBE_RETRY`], then runs again.
    async fn delete_honours_if_match(&self) -> bool {
        let mut probe = self.delete_if_match.lock().await;
        if let Some(known) = probe.cached() {
            return known;
        }
        match self.probe_delete_if_match().await {
            Some(known) => {
                *probe = DeleteProbe::Known(known);
                known
            }
            None => {
                *probe = DeleteProbe::Failed(std::time::Instant::now());
                false
            }
        }
    }

    async fn probe_delete_if_match(&self) -> Option<bool> {
        let key = format!(
            "{}probe/delete-if-match-{}",
            super::RESERVED_PREFIX,
            hex::encode(rand::random::<[u8; 8]>())
        );
        let put = self
            .client
            .put_object()
            .bucket(&self.bucket)
            .key(&key)
            .body(ByteStream::from_static(b"probe"))
            .send()
            .await
            .ok()?;
        let wrong = self
            .client
            .delete_object()
            .bucket(&self.bucket)
            .key(&key)
            .if_match("\"00000000000000000000000000000000\"")
            .send()
            .await;
        // Only a delete that went through shows the condition ignored, and
        // only a 412 that it is honoured: a timeout or a 5xx says neither.
        let honoured = match &wrong {
            Ok(_) => Some(false),
            Err(error) if precondition_failed(error) => Some(true),
            Err(_) => None,
        };
        // Leave nothing behind: on a versioned bucket what is there goes by
        // id ("null" on a suspended one), since a plain delete would only add
        // a marker.
        let mut versions: Vec<String> = put.version_id().map(str::to_string).into_iter().collect();
        if let Ok(deleted) = &wrong {
            versions.extend(deleted.version_id().map(str::to_string));
        } else if versions.is_empty() {
            let deleted = self
                .client
                .delete_object()
                .bucket(&self.bucket)
                .key(&key)
                .send()
                .await;
            // A versioned bucket that did not name the probe's version.
            if let Ok(deleted) = deleted
                && deleted.delete_marker() == Some(true)
            {
                versions.extend(deleted.version_id().map(str::to_string));
            }
        }
        versions.retain(|id| !id.is_empty());
        versions.dedup();
        for version in versions {
            let _ = self
                .client
                .delete_object()
                .bucket(&self.bucket)
                .key(&key)
                .version_id(version)
                .send()
                .await;
        }
        tracing::debug!(bucket = %self.bucket, ?honoured, "probed If-Match on DeleteObject");
        honoured
    }
}

/// The source of a server-side copy, as one HEAD read it.
struct CopySource {
    etag: String,
    /// On a versioned bucket: two versions of the same bytes share an ETag.
    version_id: Option<String>,
    size: u64,
    content_type: String,
    cache_control: Option<String>,
    content_disposition: Option<String>,
    content_encoding: Option<String>,
    content_language: Option<String>,
    metadata: HashMap<String, String>,
}

impl CopySource {
    /// The headers a copy that keeps the source's carries over.
    fn headers(&self) -> CopyHeaders {
        CopyHeaders {
            content_type: Some(self.content_type.clone()),
            cache_control: self.cache_control.clone(),
            content_disposition: self.content_disposition.clone(),
            content_encoding: self.content_encoding.clone(),
            content_language: self.content_language.clone(),
            metadata: self.metadata.clone(),
        }
    }
}

/// The headers a multipart copy sets on its new object.
#[derive(Default)]
struct CopyHeaders {
    content_type: Option<String>,
    cache_control: Option<String>,
    content_disposition: Option<String>,
    content_encoding: Option<String>,
    content_language: Option<String>,
    metadata: HashMap<String, String>,
}

/// UploadPartCopy's part size: parts are 5 MiB to 5 GiB, and 1 GiB keeps
/// the largest object (5 TiB) under 10,000 parts.
const COPY_PART_SIZE: u64 = 1024 * 1024 * 1024;
/// UploadPartCopy requests in flight at once.
const COPY_PART_CONCURRENCY: usize = 4;

/// The inclusive byte ranges of a `size`-byte copy in `part`-byte parts.
fn copy_ranges(size: u64, part: u64) -> Vec<(u64, u64)> {
    let part = part.max(1);
    (0..size.div_ceil(part))
        .map(|index| (index * part, ((index + 1) * part).min(size) - 1))
        .collect()
}

/// A copy or move onto its own source key.
fn same_key() -> BackendError {
    BackendError::Provider {
        inner_code: Some("InvalidRequest".into()),
        message: "the source and the destination are the same key".into(),
    }
}

/// A 412 answer: a precondition (`If-None-Match`, `If-Match`,
/// `x-amz-copy-source-if-match`) did not hold.
fn precondition_failed<E>(error: &SdkError<E, aws_smithy_runtime_api::http::Response>) -> bool {
    status_of(error) == Some(412)
}

/// A write's failure: with `if_none_match`, a 412 is the key being taken.
fn conditional_error<E>(
    error: SdkError<E, aws_smithy_runtime_api::http::Response>,
    if_none_match: bool,
) -> BackendError
where
    E: std::error::Error + ProvideErrorMetadata + Send + Sync + 'static,
{
    if if_none_match && precondition_failed(&error) {
        BackendError::AlreadyExists
    } else {
        map_s3_error(error)
    }
}

/// How a signed header is shown to the client: `Content-Type` and
/// `If-None-Match` in their usual case, any other as signed.
fn signed_header_name(name: &str) -> String {
    match name.to_ascii_lowercase().as_str() {
        "content-type" => "Content-Type".into(),
        "if-none-match" => "If-None-Match".into(),
        _ => name.to_string(),
    }
}

fn composite_checksum(
    value: &str,
    kind: Option<&str>,
    expected_parts: Option<usize>,
) -> Result<(), BackendError> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let (digest, count) = value
        .rsplit_once('-')
        .ok_or_else(|| multipart_invalid("invalid composite checksum"))?;
    let bytes = STANDARD
        .decode(digest)
        .map_err(|_| multipart_invalid("invalid composite checksum"))?;
    let parts = count
        .parse::<usize>()
        .map_err(|_| multipart_invalid("invalid composite checksum"))?;
    if kind.is_some_and(|k| k != "COMPOSITE")
        || bytes.len() != 32
        || STANDARD.encode(&bytes) != digest
        || !(1..=10000).contains(&parts)
        || count != parts.to_string()
        || expected_parts.is_some_and(|n| n != parts)
    {
        return Err(multipart_invalid("invalid composite checksum"));
    }
    Ok(())
}

fn multipart_invalid(message: &str) -> BackendError {
    BackendError::Provider {
        inner_code: Some("INVALID_INTEGRITY".into()),
        message: message.into(),
    }
}

/// `x-amz-copy-source`: the source bucket and its key, the key
/// percent-encoded except for its slashes.
fn copy_source(bucket: &str, key: &str) -> String {
    const KEY: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
        .remove(b'/')
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~');
    format!(
        "{bucket}/{}",
        percent_encoding::utf8_percent_encode(key, KEY)
    )
}

fn map_s3_error<E>(
    err: aws_sdk_s3::error::SdkError<E, aws_smithy_runtime_api::http::Response>,
) -> BackendError
where
    E: std::error::Error + ProvideErrorMetadata + Send + Sync + 'static,
{
    match &err {
        SdkError::ServiceError(svc) => {
            let raw = svc.raw();
            let status = raw.status().as_u16();
            // Use the SDK's own ProvideErrorMetadata::code() rather than parsing
            // a Debug print — the latter would silently drift if the SDK ever
            // changes its derive(Debug) output.
            let inner_code = svc.err().code().map(|s| s.to_string());
            match status {
                404 if inner_code.as_deref() != Some("NoSuchUpload") => BackendError::NotFound,
                401 | 403 => BackendError::AuthFailed(describe_sdk_error(&err)),
                _ => BackendError::Provider {
                    inner_code,
                    message: describe_sdk_error(&err),
                },
            }
        }
        SdkError::TimeoutError(_) => BackendError::Provider {
            inner_code: Some("Timeout".into()),
            message: describe_sdk_error(&err),
        },
        _ => BackendError::Provider {
            inner_code: None,
            message: describe_sdk_error(&err),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::fake::{FakeProvider, Seen, reply};

    async fn r2(access_key_id: &str) -> S3Backend {
        S3Backend::build(
            S3BackendOpts {
                region: "auto",
                credentials: Some(S3StaticCreds {
                    access_key_id: access_key_id.into(),
                    secret_access_key: "s".into(),
                    session_token: None,
                }),
                endpoint_url: Some(
                    "https://0123456789abcdef0123456789abcdef.r2.cloudflarestorage.com".into(),
                ),
                force_path_style: false,
                provider_tag: "r2",
                fast_fail: true,
            },
            "bucket".into(),
        )
        .await
        .unwrap()
    }

    #[test]
    fn a_probe_that_could_not_run_is_retried_after_ten_minutes() {
        assert_eq!(DeleteProbe::Unknown.cached(), None);
        assert_eq!(DeleteProbe::Known(true).cached(), Some(true));
        assert_eq!(DeleteProbe::Known(false).cached(), Some(false));
        let now = std::time::Instant::now();
        assert_eq!(
            DeleteProbe::Failed(now).cached(),
            Some(false),
            "a HEAD meanwhile"
        );
        if let Some(earlier) = now.checked_sub(PROBE_RETRY + std::time::Duration::from_secs(1)) {
            assert_eq!(DeleteProbe::Failed(earlier).cached(), None, "probed again");
        }
    }

    async fn on(provider: &FakeProvider) -> S3Backend {
        S3Backend::build(
            S3BackendOpts {
                region: "us-east-1",
                credentials: Some(S3StaticCreds {
                    access_key_id: "k".into(),
                    secret_access_key: "s".into(),
                    session_token: None,
                }),
                endpoint_url: Some(provider.url.clone()),
                force_path_style: true,
                provider_tag: "s3",
                fast_fail: true,
            },
            "bucket".into(),
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn a_relay_upload_s3_did_not_abort_can_be_aborted_again() {
        const MIB: usize = 1024 * 1024;
        const GONE: &str = "<Error><Code>NoSuchUpload</Code><Message>gone</Message></Error>";
        for (status, body) in [(204, ""), (404, GONE)] {
            let provider = FakeProvider::start(move |before, now| match now.method.as_str() {
                "POST" => reply(
                    200,
                    &[],
                    "<InitiateMultipartUploadResult><UploadId>u</UploadId></InitiateMultipartUploadResult>",
                ),
                "PUT" => reply(200, &[("etag", "\"part\"")], ""),
                _ if before.iter().any(|seen| seen.method == "DELETE") => reply(status, &[], body),
                _ => reply(403, &[], "<Error><Code>AccessDenied</Code></Error>"),
            })
            .await;
            let mut upload = on(&provider)
                .await
                .begin_relay_upload(RelayUploadReq {
                    key: "big.bin".into(),
                    content_type: "application/octet-stream".into(),
                    size: 9 * MIB as u64,
                    if_none_match: false,
                })
                .await
                .unwrap();
            upload.write(&vec![0; 8 * MIB + 1]).await.unwrap();
            let error = upload.abort().await.unwrap_err();
            assert!(matches!(error, BackendError::AuthFailed(_)), "{error}");
            upload.abort().await.unwrap();
            // Done: nothing more is asked.
            upload.abort().await.unwrap();
            let seen = provider.seen();
            let aborts = seen.iter().filter(|seen| seen.method == "DELETE");
            assert_eq!(
                aborts
                    .map(|seen| seen.query["uploadId"].as_str())
                    .collect::<Vec<_>>(),
                ["u"; 2]
            );
        }
    }

    #[tokio::test]
    async fn every_relay_part_but_the_last_has_the_same_size() {
        const MIB: usize = 1024 * 1024;
        let provider = FakeProvider::start(|_, now| match now.method.as_str() {
            "POST" if now.query.contains_key("uploads") => reply(
                200,
                &[],
                "<InitiateMultipartUploadResult><UploadId>u</UploadId></InitiateMultipartUploadResult>",
            ),
            "POST" => reply(
                200,
                &[],
                "<CompleteMultipartUploadResult><ETag>&quot;e-3&quot;</ETag></CompleteMultipartUploadResult>",
            ),
            _ => reply(200, &[("etag", "\"part\"")], ""),
        })
        .await;
        let body: Vec<u8> = (0..20 * MIB).map(|i| (i % 251) as u8).collect();
        let mut upload = on(&provider)
            .await
            .begin_relay_upload(RelayUploadReq {
                key: "big.bin".into(),
                content_type: "application/octet-stream".into(),
                size: body.len() as u64,
                if_none_match: false,
            })
            .await
            .unwrap();
        assert_eq!(upload.buffer_bytes(), 8 * MIB as u64, "one part");
        for chunk in body.chunks(5 * MIB + 1) {
            upload.write(chunk).await.unwrap();
        }
        upload.prepare_finish().await.unwrap();
        let done = upload.finish().await.unwrap();
        assert_eq!(done.size, body.len() as u64);
        let parts: Vec<Seen> = provider
            .seen()
            .into_iter()
            .filter(|seen| seen.method == "PUT")
            .collect();
        let sizes: Vec<usize> = parts.iter().map(|part| part.body.len()).collect();
        assert_eq!(sizes, [8 * MIB, 8 * MIB, 4 * MIB]);
        let sent: Vec<u8> = parts.into_iter().flat_map(|part| part.body).collect();
        assert!(sent == body);
    }

    #[tokio::test]
    async fn a_move_leaves_a_source_overwritten_with_the_same_bytes() {
        // (the source's version after the copy, whether it is removed)
        for (after, removed) in [("v2", false), ("v1", true)] {
            let provider = FakeProvider::start(move |before, now| {
                let source = now.path == "/bucket/from.txt";
                match now.method.as_str() {
                    "HEAD" => {
                        let copied = before.iter().any(|seen| seen.path == "/bucket/to.txt");
                        let version = if copied { after } else { "v1" };
                        // The same bytes, so the same ETag.
                        let headers = [("etag", "\"same\""), ("x-amz-version-id", version)];
                        reply(200, &headers, "")
                    }
                    "PUT" if !source => reply(
                        200,
                        &[],
                        "<CopyObjectResult><ETag>&quot;same&quot;</ETag></CopyObjectResult>",
                    ),
                    _ => reply(200, &[], ""),
                }
            })
            .await;
            let moved = on(&provider)
                .await
                .move_object(&MoveReq {
                    source_key: "from.txt".into(),
                    key: "to.txt".into(),
                    if_none_match: false,
                })
                .await
                .unwrap()
                .unwrap();
            assert_eq!(moved.source.deleted, removed, "{after}");
            let deleted = provider
                .seen()
                .iter()
                .any(|seen| seen.method == "DELETE" && seen.path == "/bucket/from.txt");
            assert_eq!(deleted, removed, "{after}");
        }
    }

    /// Probes a bucket whose PUT answers `version` and whose DELETE with a
    /// condition answers `wrong`: what the probe learned, and the versions it
    /// deleted afterwards (`None`: a plain delete).
    async fn probed(
        version: Option<&'static str>,
        wrong: (u16, Option<&'static str>),
        plain: Option<&'static str>,
    ) -> (Option<bool>, Vec<Option<String>>) {
        fn versioned(status: u16, version: Option<&str>, marker: bool) -> axum::response::Response {
            let mut headers = Vec::new();
            if let Some(version) = version {
                headers.push(("x-amz-version-id", version));
                if marker {
                    headers.push(("x-amz-delete-marker", "true"));
                }
            }
            reply(status, &headers, "")
        }
        let provider = FakeProvider::start(move |_, now| match now.method.as_str() {
            "PUT" => versioned(200, version, false),
            _ if now.headers.contains_key("if-match") => versioned(wrong.0, wrong.1, true),
            _ if now.query.contains_key("versionId") => reply(204, &[], ""),
            _ => versioned(204, plain, true),
        })
        .await;
        let learned = on(&provider).await.probe_delete_if_match().await;
        let cleaned = provider
            .seen()
            .iter()
            .filter(|seen| seen.method == "DELETE" && !seen.headers.contains_key("if-match"))
            .map(|seen| seen.query.get("versionId").cloned())
            .collect();
        (learned, cleaned)
    }

    #[tokio::test]
    async fn the_delete_probe_learns_only_from_a_clear_answer_and_leaves_nothing() {
        let id = |id: &str| Some(id.to_string());
        // Honoured: the object is still there, and goes by its version.
        assert_eq!(
            probed(None, (412, None), None).await,
            (Some(true), vec![None])
        );
        assert_eq!(
            probed(Some("v1"), (412, None), None).await,
            (Some(true), vec![id("v1")])
        );
        assert_eq!(
            probed(Some("null"), (412, None), None).await,
            (Some(true), vec![id("null")]),
            "a suspended bucket: a plain delete would leave a marker"
        );
        // A version the PUT did not name: the marker the delete left goes.
        assert_eq!(
            probed(None, (412, None), Some("null")).await,
            (Some(true), vec![None, id("null")])
        );
        // Ignored: the delete went through.
        assert_eq!(probed(None, (204, None), None).await, (Some(false), vec![]));
        assert_eq!(
            probed(Some("v1"), (204, Some("m1")), None).await,
            (Some(false), vec![id("v1"), id("m1")])
        );
        // Neither: nothing is learned, and the probe runs again later.
        assert_eq!(
            probed(Some("v1"), (503, None), None).await,
            (None, vec![id("v1")])
        );
    }

    #[test]
    fn a_relay_part_never_exceeds_64_mib() {
        const MIB: u64 = 1024 * 1024;
        assert_eq!(relay_part_size(0), Some(RELAY_PART_MIN));
        assert_eq!(relay_part_size(80_000 * MIB), Some(RELAY_PART_MIN));
        assert_eq!(relay_part_size(80_001 * MIB), Some(9 * MIB as usize));
        assert_eq!(relay_part_size(RELAY_MAX), Some(RELAY_PART_MAX));
        assert_eq!(relay_part_size(RELAY_MAX + 1), None);
        assert_eq!(relay_part_size(5 * 1024 * 1024 * MIB), None);
    }

    #[test]
    fn multipart_copies_cover_the_object_in_order() {
        const MIB: u64 = 1024 * 1024;
        assert!(copy_ranges(0, 5 * MIB).is_empty());
        assert_eq!(copy_ranges(1, 5 * MIB), vec![(0, 0)]);
        assert_eq!(copy_ranges(5 * MIB, 5 * MIB), vec![(0, 5 * MIB - 1)]);
        assert_eq!(
            copy_ranges(12 * MIB, 5 * MIB),
            vec![
                (0, 5 * MIB - 1),
                (5 * MIB, 10 * MIB - 1),
                (10 * MIB, 12 * MIB - 1)
            ]
        );
        // The largest object fits in under 10,000 parts.
        assert!(copy_ranges(5 * 1024 * 1024 * MIB, COPY_PART_SIZE).len() <= 10_000);
    }

    #[test]
    fn the_copy_source_encodes_the_key_but_its_slashes() {
        assert_eq!(
            copy_source("workers-staging", "staging/1f/iii app+1 (1).dmg"),
            "workers-staging/staging/1f/iii%20app%2B1%20%281%29.dmg"
        );
        assert_eq!(copy_source("b", "a/b_c-d.e~f"), "b/a/b_c-d.e~f");
    }

    #[tokio::test]
    async fn buckets_on_other_credentials_or_providers_do_not_copy_server_side() {
        let target = r2("key-a").await;
        let req = CopyReq {
            source_key: "a".into(),
            key: "b".into(),
            ..Default::default()
        };
        let other_key = r2("key-b").await;
        assert!(target.copy_from(&other_key, &req).await.unwrap().is_none());
        let mock = crate::backend::mock::MockBackend::default();
        assert!(target.copy_from(&mock, &req).await.unwrap().is_none());
        assert_eq!(target.copy_scope, r2("key-a").await.copy_scope);
    }

    #[test]
    fn composite_checksum_requires_canonical_digest_and_consistent_type_and_count() {
        let value = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=-2";
        assert!(composite_checksum(value, None, Some(2)).is_ok());
        assert!(composite_checksum(value, Some("COMPOSITE"), None).is_ok());
        assert!(composite_checksum(value, Some("FULL_OBJECT"), Some(2)).is_err());
        assert!(composite_checksum(value, None, Some(1)).is_err());
        assert!(composite_checksum("invalid-2", None, None).is_err());
        assert!(
            composite_checksum("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=", None, None).is_err()
        );
    }

    #[tokio::test]
    async fn head_tells_an_object_encrypted_with_a_key_of_kms() {
        for (kind, may_need_key) in [
            ("aws:kms", true),
            ("aws:kms:dsse", true),
            ("aws:new", true),
            ("AES256", false),
            ("", false),
        ] {
            let provider = FakeProvider::start(move |_, _| {
                let headers = [("x-amz-server-side-encryption", kind)];
                reply(200, &headers[..usize::from(!kind.is_empty())], "")
            })
            .await;
            let backend = on(&provider).await;
            let head = backend.head(HeadReq {
                key: "a.jpg".into(),
                ..HeadReq::default()
            });
            assert_eq!(head.await.unwrap().may_need_key, may_need_key, "{kind}");
        }
    }

    #[tokio::test]
    async fn the_source_is_the_bucket_whatever_the_key() {
        const ACCOUNT: &str = "https://0123456789abcdef0123456789abcdef.r2.cloudflarestorage.com";
        let source = async |tag, region, key: &str, endpoint: Option<&str>, bucket: &str| {
            let backend = S3Backend::build(
                S3BackendOpts {
                    region,
                    credentials: Some(S3StaticCreds {
                        access_key_id: key.into(),
                        secret_access_key: format!("secret of {key}"),
                        session_token: None,
                    }),
                    endpoint_url: endpoint.map(str::to_string),
                    force_path_style: false,
                    provider_tag: tag,
                    fast_fail: true,
                },
                bucket.into(),
            );
            backend.await.unwrap().source()
        };
        let r2 = source("r2", "auto", "old-key", Some(ACCOUNT), "shelf").await;
        let rotated = source("r2", "auto", "new-key", Some(ACCOUNT), "shelf").await;
        assert_eq!(r2, rotated);
        let secret = "https://ana:hunter2@storage.example:9000/base?token=hunter3";
        let mut all = vec![
            r2,
            source("r2", "auto", "k", Some(ACCOUNT), "other").await,
            source(
                "r2",
                "auto",
                "k",
                Some(&ACCOUNT.replace("0123", "3210")),
                "shelf",
            )
            .await,
            source("s3", "us-east-1", "k", None, "shelf").await,
            source("s3", "cn-north-1", "k", None, "shelf").await,
            source("s3", "us-east-1", "k", Some(secret), "shelf").await,
        ];
        assert_eq!(
            all.last().unwrap(),
            "s3\nhttps://storage.example:9000/base\nus-east-1\nshelf",
            "nothing of a credential"
        );
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 6);
    }

    #[tokio::test]
    async fn head_preserves_full_object_sha256_in_both_modes() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0; 4096];
                let _ = stream.read(&mut buf).await.unwrap();
                stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nContent-Type: text/plain\r\nx-amz-checksum-sha256: AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\r\nx-amz-checksum-type: FULL_OBJECT\r\nConnection: close\r\n\r\n").await.unwrap();
            }
        });
        let backend = S3Backend::build(
            S3BackendOpts {
                region: "us-east-1",
                credentials: Some(S3StaticCreds {
                    access_key_id: "test".into(),
                    secret_access_key: "test".into(),
                    session_token: None,
                }),
                endpoint_url: Some(format!("http://{addr}")),
                force_path_style: true,
                provider_tag: "s3",
                fast_fail: true,
            },
            "bucket".into(),
        )
        .await
        .unwrap();
        for mode in [false, true] {
            let head = backend
                .head(HeadReq {
                    key: "key".into(),
                    version_id: None,
                    checksum_mode: mode,
                })
                .await
                .unwrap();
            assert_eq!(
                head.checksum_sha256.as_deref(),
                Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")
            );
            assert_eq!(head.checksum_type.as_deref(), Some("FULL_OBJECT"));
        }
        server.await.unwrap();
    }

    #[tokio::test]
    async fn multipart_list_consumes_all_pages_with_optional_checksums() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for number in 1..=2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                loop {
                    let mut buf = [0; 4096];
                    let n = stream.read(&mut buf).await.unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&buf[..n]);
                    if bytes.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                let request = String::from_utf8(bytes).unwrap();
                if number == 2 {
                    assert!(request.contains("part-number-marker=1"));
                }
                let body = format!(
                    "<ListPartsResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><IsTruncated>{}</IsTruncated>{}<Part><PartNumber>{}</PartNumber><ETag>\"opaque{}\"</ETag><Size>1</Size>{}</Part></ListPartsResult>",
                    number == 1,
                    if number == 1 {
                        "<NextPartNumberMarker>1</NextPartNumberMarker>"
                    } else {
                        ""
                    },
                    number,
                    number,
                    if number == 1 {
                        "<ChecksumSHA256>AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=</ChecksumSHA256>"
                    } else {
                        ""
                    }
                );
                stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).as_bytes()).await.unwrap();
            }
        });
        let backend = S3Backend::build(
            S3BackendOpts {
                region: "us-east-1",
                credentials: Some(S3StaticCreds {
                    access_key_id: "test".into(),
                    secret_access_key: "test".into(),
                    session_token: None,
                }),
                endpoint_url: Some(format!("http://{addr}")),
                force_path_style: true,
                provider_tag: "s3",
                fast_fail: true,
            },
            "bucket".into(),
        )
        .await
        .unwrap();
        let result = backend
            .multipart_list(&crate::handlers::multipart::Identity {
                bucket: "alias".into(),
                key: "key".into(),
                upload_id: "id".into(),
            })
            .await
            .unwrap();
        server.await.unwrap();
        assert_eq!(result.parts.len(), 2);
        assert_eq!(result.parts[0].etag, "\"opaque1\"");
        assert_eq!(result.parts[1].part_number, 2);
        let wire = serde_json::to_value(&result).unwrap();
        assert_eq!(
            wire["parts"][0]["checksum_sha256"],
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
        );
        assert!(wire["parts"][1].get("checksum_sha256").is_none());
    }

    #[tokio::test]
    async fn multipart_presign_binds_the_part_with_the_header_the_provider_enforces() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let checksum = STANDARD.encode([0xab; 32]);
        let req = crate::handlers::multipart::PresignReq {
            bucket: "alias".into(),
            key: "key".into(),
            upload_id: "id".into(),
            part_number: 1,
            size: 5,
            checksum_sha256: checksum.clone(),
            expires_in_seconds: 60,
        };
        let s3 = S3Backend::build(
            S3BackendOpts {
                region: "us-east-1",
                credentials: Some(S3StaticCreds {
                    access_key_id: "test".into(),
                    secret_access_key: "test".into(),
                    session_token: None,
                }),
                endpoint_url: None,
                force_path_style: false,
                provider_tag: "s3",
                fast_fail: true,
            },
            "bucket".into(),
        )
        .await
        .unwrap();
        for (backend, header, value) in [
            (s3, "x-amz-checksum-sha256", checksum),
            // R2 answers 501 to that header on UploadPart.
            (r2("key").await, "x-amz-content-sha256", "ab".repeat(32)),
        ] {
            let signed = backend.multipart_presign(&req).await.unwrap();
            assert_eq!(signed.headers, HashMap::from([(header.into(), value)]));
            let url = url::Url::parse(&signed.url).unwrap();
            let bound = url.query_pairs().find(|(k, _)| k == "X-Amz-SignedHeaders");
            assert_eq!(bound.unwrap().1, format!("content-length;host;{header}"));
        }
    }

    #[tokio::test]
    async fn build_with_static_creds_does_not_panic() {
        // Construction-only smoke; no real network call.
        let r = S3Backend::build(
            S3BackendOpts {
                region: "us-east-1",
                credentials: Some(S3StaticCreds {
                    access_key_id: "AKIATEST".into(),
                    secret_access_key: "secret".into(),
                    session_token: None,
                }),
                endpoint_url: None,
                force_path_style: false,
                provider_tag: "s3",
                fast_fail: false,
            },
            "test-bucket".into(),
        )
        .await;
        assert!(r.is_ok());
    }

    #[tokio::test]
    async fn build_with_endpoint_url_does_not_panic() {
        // Used by R2 / local backends.
        let r = S3Backend::build(
            S3BackendOpts {
                region: "auto",
                credentials: Some(S3StaticCreds {
                    access_key_id: "k".into(),
                    secret_access_key: "s".into(),
                    session_token: None,
                }),
                endpoint_url: Some("http://127.0.0.1:9000".into()),
                force_path_style: true,
                provider_tag: "local",
                fast_fail: false,
            },
            "scratch".into(),
        )
        .await;
        assert!(r.is_ok());
    }

    #[test]
    fn content_range_gives_start_and_total() {
        assert_eq!(parse_content_range("bytes 0-99/1234"), Some((0, 1234)));
        assert_eq!(parse_content_range("bytes 100-199/200"), Some((100, 200)));
        assert_eq!(parse_content_range("bytes */1234"), None);
        assert_eq!(parse_content_range("items 0-1/2"), None);
    }

    #[tokio::test]
    async fn the_location_constraint_follows_the_aws_rule() {
        let build = |region: &'static str, tag: &'static str| async move {
            S3Backend::build(
                S3BackendOpts {
                    region,
                    credentials: None,
                    endpoint_url: None,
                    force_path_style: false,
                    provider_tag: tag,
                    fast_fail: true,
                },
                "b".into(),
            )
            .await
            .unwrap()
            .location_constraint
        };
        assert_eq!(build("us-east-1", "s3").await, None);
        assert_eq!(build("eu-west-1", "s3").await.as_deref(), Some("eu-west-1"));
        assert_eq!(build("auto", "r2").await, None);
        assert_eq!(build("eu-west-1", "r2").await, None);
    }
}
