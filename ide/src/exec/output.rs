//! Retained host command output, separate from the file pre-image store.
//! One worker owns the directory. Session identity is invocation metadata,
//! never a model-written argument; engine credentials remain trusted.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::STANDARD};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

use super::error::ExecError;

const MAX_STREAM_BYTES: usize = 64 * 1024 * 1024;
/// Keep both normalized content and details below the default harness cap,
/// including JSON escaping. Smaller custom harness caps need separate tuning.
pub const MAX_PREVIEW_BYTES: usize = 8192;
pub const MAX_PAGE_BYTES: usize = 64 * 1024;
/// Default recall page. Larger pages mean fewer turns to drain a stream; a page
/// that would not fit the harness result cap is shrunk and reports the shorter
/// `next_offset_bytes` instead.
pub const DEFAULT_PAGE_BYTES: usize = 32 * 1024;
static STORE_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OutputRetentionConfig {
    /// Enable opt-in host output retention and recall. Default false.
    pub enabled: bool,
    /// Private directory owned by a single worker; relative to Compose root.
    pub data_dir: String,
    /// Per-stream retained-call preview cap (1..8192 bytes). The smaller of
    /// this and max_output_bytes applies. Does not limit stored raw output.
    pub preview_bytes: usize,
    /// Retain when the call omits `retain_output`. Off by default so a worker
    /// never changes its response shape until an operator asks for it; an
    /// explicit `retain_output: false` still opts a call out.
    pub default_retain: bool,
    /// Per-stream capture cap, independent of the inline preview cap.
    pub max_stream_bytes: usize,
    /// Total on-disk budget, including JSON/base64 overhead (minimum 1024).
    pub max_total_bytes: u64,
    /// Maximum lifetime; capacity eviction may happen earlier.
    pub retention_secs: u64,
}

impl Default for OutputRetentionConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            data_dir: iii_worker_paths::default_path("data/shell/output"),
            preview_bytes: MAX_PREVIEW_BYTES,
            default_retain: false,
            max_stream_bytes: 8 * 1024 * 1024,
            max_total_bytes: 256 * 1024 * 1024,
            retention_secs: 3600,
        }
    }
}

impl OutputRetentionConfig {
    pub fn validate(&self) -> Result<(), ExecError> {
        if !self.enabled {
            return Err(ExecError::new("S210", "output_retention is disabled"));
        }
        if self.data_dir.trim().is_empty()
            || !(1..=MAX_PREVIEW_BYTES).contains(&self.preview_bytes)
            || !(1..=MAX_STREAM_BYTES).contains(&self.max_stream_bytes)
            || self.max_total_bytes < 1024
            || self.retention_secs == 0
        {
            return Err(ExecError::new(
                "S210",
                "invalid output_retention limits (preview_bytes: 1..8192)",
            ));
        }
        Ok(())
    }
    fn directory(&self) -> PathBuf {
        iii_worker_paths::resolve_path(&self.data_dir)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StreamInfo {
    pub bytes_seen: u64,
    pub bytes_stored: usize,
    /// True if capture hit its cap or a pipe read failed.
    pub incomplete: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct OutputRef {
    pub id: String,
    /// Unix seconds; capacity eviction may make this unavailable earlier.
    pub expires_at: u64,
    pub stdout: StreamInfo,
    pub stderr: StreamInfo,
}

#[derive(Debug)]
pub struct CapturedStream {
    pub bytes: Vec<u8>,
    pub bytes_seen: u64,
    pub read_failed: bool,
}
impl CapturedStream {
    fn info(&self) -> StreamInfo {
        StreamInfo {
            bytes_seen: self.bytes_seen,
            bytes_stored: self.bytes.len(),
            incomplete: self.read_failed || self.bytes_seen > self.bytes.len() as u64,
        }
    }
}
#[derive(Debug)]
pub struct CapturedOutput {
    pub stdout: CapturedStream,
    pub stderr: CapturedStream,
}
#[derive(Serialize, Deserialize)]
struct StoredOutput {
    owner: String,
    reference: OutputRef,
    stdout_base64: String,
    stderr_base64: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RecallRequest {
    pub id: String,
    pub stream: OutputStream,
    #[serde(default)]
    pub offset_bytes: usize,
    #[serde(default = "default_page_bytes")]
    pub max_bytes: usize,
}
fn default_page_bytes() -> usize {
    DEFAULT_PAGE_BYTES
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum OutputStream {
    Stdout,
    Stderr,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RecallResponse {
    pub id: String,
    pub content: String,
    /// utf8 for text; base64 for binary or a partial UTF-8 capture.
    pub encoding: &'static str,
    pub offset_bytes: usize,
    pub next_offset_bytes: usize,
    pub bytes_stored: usize,
    pub bytes_seen: u64,
    /// End of retained bytes, not necessarily the full original stream.
    pub eof: bool,
    pub incomplete: bool,
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn io_error(error: impl std::fmt::Display) -> ExecError {
    ExecError::new("S216", format!("retained output: {error}"))
}

/// Harness 1.14+ compatibility baseline. No caller-written identity fallback.
/// Calls/carriers without the metadata stamp fail closed.
pub fn owner() -> Result<String, ExecError> {
    iii_sdk::current_invocation()
        .and_then(|ctx| ctx.metadata)
        .and_then(|meta| {
            meta.get("__harness_session")
                .and_then(|s| s.as_str())
                .map(str::to_owned)
        })
        .filter(|s| !s.trim().is_empty() && s.len() <= 4096)
        .ok_or_else(|| {
            ExecError::new(
                "S210",
                "retained output requires __harness_session invocation metadata (harness >= 1.14)",
            )
        })
}
fn valid_id(id: &str) -> bool {
    id.strip_prefix("out_")
        .and_then(|s| uuid::Uuid::parse_str(s).ok())
        .is_some_and(|uuid| id == format!("out_{uuid}"))
}

/// Reject invalid configuration/permissions before any command is spawned.
pub async fn prepare(cfg: &OutputRetentionConfig) -> Result<(), ExecError> {
    cfg.validate()?;
    let dir = cfg.directory();
    let mut builder = tokio::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(&dir).await.map_err(io_error)?;
    let metadata = tokio::fs::symlink_metadata(&dir).await.map_err(io_error)?;
    if !metadata.is_dir() || metadata.is_symlink() {
        return Err(io_error(
            "data_dir must be a private directory, not a symlink",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o7777 != 0o700 {
            return Err(io_error("data_dir must have mode 0700"));
        }
    }
    Ok(())
}

/// Bounded buffers are persisted after execution; crashes during execution do
/// not guarantee recovery. A persistence failure is not a command failure.
pub async fn persist(
    cfg: &OutputRetentionConfig,
    session_id: &str,
    output: CapturedOutput,
) -> Result<OutputRef, ExecError> {
    cfg.validate()?;
    let reference = OutputRef {
        id: format!("out_{}", uuid::Uuid::new_v4()),
        expires_at: now().saturating_add(cfg.retention_secs),
        stdout: output.stdout.info(),
        stderr: output.stderr.info(),
    };
    let stored = StoredOutput {
        owner: session_id.to_string(),
        reference: reference.clone(),
        stdout_base64: STANDARD.encode(&output.stdout.bytes),
        stderr_base64: STANDARD.encode(&output.stderr.bytes),
    };
    let payload = serde_json::to_vec(&stored).map_err(io_error)?;
    if payload.len() as u64 > cfg.max_total_bytes {
        return Err(io_error(
            "captured output exceeds total store budget; output was not retained",
        ));
    }
    let _guard = STORE_LOCK.lock().await;
    let dir = cfg.directory();
    evict(&dir, cfg, payload.len() as u64).await?;
    let pending = dir.join(format!("{}.tmp", reference.id));
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let result = async {
        let mut file = options.open(&pending).await.map_err(io_error)?;
        file.write_all(&payload).await.map_err(io_error)?;
        file.sync_all().await.map_err(io_error)?;
        drop(file);
        tokio::fs::rename(&pending, dir.join(format!("{}.json", reference.id)))
            .await
            .map_err(io_error)
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&pending).await;
    }
    result?;
    Ok(reference)
}

async fn evict(dir: &Path, cfg: &OutputRetentionConfig, incoming: u64) -> Result<(), ExecError> {
    let mut entries = tokio::fs::read_dir(dir).await.map_err(io_error)?;
    let mut retained = Vec::new();
    let mut total = 0u64;
    while let Some(entry) = entries.next_entry().await.map_err(io_error)? {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let id = name
            .strip_suffix(".json")
            .or_else(|| name.strip_suffix(".tmp"));
        if !id.is_some_and(valid_id) {
            continue;
        }
        let metadata = tokio::fs::symlink_metadata(entry.path())
            .await
            .map_err(io_error)?;
        if !metadata.is_file() || metadata.is_symlink() {
            continue;
        }
        let modified = metadata
            .modified()
            .map_err(io_error)?
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if name.ends_with(".tmp") || now() >= modified.saturating_add(cfg.retention_secs) {
            tokio::fs::remove_file(entry.path())
                .await
                .map_err(io_error)?;
        } else {
            total = total.saturating_add(metadata.len());
            retained.push((modified, entry.path(), metadata.len()));
        }
    }
    retained.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    for (_, path, bytes) in retained {
        if total.saturating_add(incoming) <= cfg.max_total_bytes {
            break;
        }
        tokio::fs::remove_file(path).await.map_err(io_error)?;
        total = total.saturating_sub(bytes);
    }
    Ok(())
}

pub async fn recall(
    cfg: &OutputRetentionConfig,
    req: RecallRequest,
) -> Result<RecallResponse, ExecError> {
    cfg.validate()?;
    let session_id = owner()?;
    if !valid_id(&req.id) {
        return Err(ExecError::new("S223", "unknown retained output"));
    }
    if !(4..=MAX_PAGE_BYTES).contains(&req.max_bytes) {
        return Err(ExecError::new(
            "S210",
            "max_bytes must be between 4 and 65536",
        ));
    }
    let _guard = STORE_LOCK.lock().await;
    let path = cfg.directory().join(format!("{}.json", req.id));
    let mut options = tokio::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let file = options.open(&path).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ExecError::new("S223", "unknown or evicted retained output")
        } else {
            io_error(e)
        }
    })?;
    let metadata = file.metadata().await.map_err(io_error)?;
    let max_record_bytes = (MAX_STREAM_BYTES as u64 * 2).div_ceil(3) * 4 + 16384;
    if !metadata.is_file() || metadata.len() > max_record_bytes {
        return Err(io_error("invalid retained output record"));
    }
    use tokio::io::AsyncReadExt;
    let mut payload = Vec::new();
    file.take(max_record_bytes + 1)
        .read_to_end(&mut payload)
        .await
        .map_err(io_error)?;
    if payload.len() as u64 > max_record_bytes {
        return Err(io_error("invalid retained output record"));
    }
    let stored: StoredOutput = serde_json::from_slice(&payload).map_err(io_error)?;
    if stored.owner != session_id {
        return Err(ExecError::new("S223", "unknown or evicted retained output"));
    }
    if now() >= stored.reference.expires_at {
        tokio::fs::remove_file(&path).await.map_err(io_error)?;
        return Err(ExecError::new("S224", "retained output expired"));
    }
    let (encoded, info) = match req.stream {
        OutputStream::Stdout => (&stored.stdout_base64, &stored.reference.stdout),
        OutputStream::Stderr => (&stored.stderr_base64, &stored.reference.stderr),
    };
    let bytes = STANDARD.decode(encoded).map_err(io_error)?;
    page(&req, &bytes, info)
}
/// The harness replaces a result whose serialized `content` + `details` exceed
/// its default cap, which would drop the page instead of delivering it. This
/// mirrors that measurement: the page text carries the response as JSON, so
/// escaped bytes are counted twice (once in the text, once in `details`).
const HARNESS_RESULT_CAP: usize = 262_144;

fn envelope_len(response: &RecallResponse) -> usize {
    let Ok(text) = serde_json::to_string(response) else {
        return usize::MAX;
    };
    let content = serde_json::json!([{ "type": "text", "text": text }]);
    serde_json::to_vec(&(content, response)).map_or(usize::MAX, |bytes| bytes.len())
}

fn page_of(
    req: &RecallRequest,
    info: &StreamInfo,
    bytes: &[u8],
    end: usize,
    content: String,
    encoding: &'static str,
) -> RecallResponse {
    RecallResponse {
        id: req.id.clone(),
        content,
        encoding,
        offset_bytes: req.offset_bytes,
        next_offset_bytes: end,
        bytes_stored: bytes.len(),
        bytes_seen: info.bytes_seen,
        eof: end == bytes.len(),
        incomplete: info.incomplete,
    }
}

fn aligned(mut end: usize, offset: usize, text: &str) -> usize {
    while end > offset && !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

fn page(req: &RecallRequest, bytes: &[u8], info: &StreamInfo) -> Result<RecallResponse, ExecError> {
    let offset = req.offset_bytes;
    if offset > bytes.len() {
        return Err(ExecError::new(
            "S210",
            "offset_bytes exceeds retained stream length",
        ));
    }
    let requested_end = offset.saturating_add(req.max_bytes).min(bytes.len());
    let fits = |response: &RecallResponse| envelope_len(response) <= HARNESS_RESULT_CAP;

    // Valid UTF-8 at a character boundary: readable pages first, then base64 for
    // the same span (no escapes), then progressively smaller UTF-8 pages.
    if let Ok(text) = std::str::from_utf8(bytes) {
        if !text.is_char_boundary(offset) {
            return Err(ExecError::new(
                "S210",
                "offset_bytes must be a UTF-8 character boundary",
            ));
        }
        let mut end = aligned(requested_end, offset, text);
        let candidate = page_of(req, info, bytes, end, text[offset..end].to_string(), "utf8");
        if fits(&candidate) {
            return Ok(candidate);
        }
        // NUL-heavy text escapes past the cap. Keep the aligned end even
        // for base64: the next call must start at a UTF-8 boundary too.
        let candidate = page_of(
            req,
            info,
            bytes,
            end,
            STANDARD.encode(&bytes[offset..end]),
            "base64",
        );
        if fits(&candidate) {
            return Ok(candidate);
        }
        loop {
            if end == offset {
                return Err(ExecError::new(
                    "S210",
                    "retained output page does not fit the result cap; lower max_bytes",
                ));
            }
            end = aligned(offset + (end - offset) / 2, offset, text);
            let candidate = page_of(req, info, bytes, end, text[offset..end].to_string(), "utf8");
            if fits(&candidate) {
                return Ok(candidate);
            }
        }
    }

    // Binary or a partial UTF-8 capture: base64 keeps original bytes.
    let mut end = requested_end;
    loop {
        let candidate = page_of(
            req,
            info,
            bytes,
            end,
            STANDARD.encode(&bytes[offset..end]),
            "base64",
        );
        if fits(&candidate) {
            return Ok(candidate);
        }
        if end == offset {
            return Err(ExecError::new(
                "S210",
                "retained output page does not fit the result cap; lower max_bytes",
            ));
        }
        end = offset + (end - offset) / 2;
    }
}
