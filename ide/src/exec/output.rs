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
const MAX_OWNER_BYTES: usize = 4096;
// Each stream has its own base64 padding. A session byte can expand to six
// JSON bytes (e.g. \u0001); the remaining fixed fields fit within 1024 bytes.
// Use the format's hard limit, not live config, so reducing capture limits does
// not make previously accepted records unreadable.
const MAX_RECORD_BYTES: u64 =
    2 * (MAX_STREAM_BYTES as u64).div_ceil(3) * 4 + (MAX_OWNER_BYTES as u64 * 6) + 1024;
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
    /// Per-stream capture cap, independent of the inline preview cap.
    pub max_stream_bytes: usize,
    /// Committed record budget including JSON/base64 (minimum 1024).
    /// Temporary replacement staging needs additional disk headroom.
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
        let invalid = if self.data_dir.trim().is_empty() {
            Some("data_dir must not be empty")
        } else if !(1..=MAX_PREVIEW_BYTES).contains(&self.preview_bytes) {
            Some("preview_bytes must be between 1 and 8192")
        } else if !(1..=MAX_STREAM_BYTES).contains(&self.max_stream_bytes) {
            Some("max_stream_bytes must be between 1 and 67108864")
        } else if self.max_total_bytes < 1024 {
            Some("max_total_bytes must be at least 1024")
        } else if self.retention_secs == 0 {
            Some("retention_secs must be greater than 0")
        } else {
            None
        };
        if let Some(message) = invalid {
            return Err(ExecError::new(
                "S210",
                format!("output_retention.{message}"),
            ));
        }
        Ok(())
    }
    pub(crate) fn directory(&self) -> PathBuf {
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
    /// utf8 for text; base64 for binary, a partial UTF-8 capture, or valid
    /// UTF-8 whose JSON escaping exceeds the result budget. Decode according
    /// to this field, even when the original stream is known to be text.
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
        .filter(|s| !s.trim().is_empty() && s.len() <= MAX_OWNER_BYTES)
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
    crate::path::retained::validate_directory(&dir).map_err(io_error)?;
    crate::path::retained::protect(&dir).map_err(io_error)?;
    let mut builder = tokio::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(&dir).await.map_err(io_error)?;
    crate::path::retained::validate_directory(&dir).map_err(io_error)?;
    Ok(())
}

/// Bounded buffers are persisted after execution; crashes during execution do
/// not guarantee recovery. A persistence failure is not a command failure.
pub async fn persist(
    cfg: &OutputRetentionConfig,
    session_id: &str,
    output: CapturedOutput,
) -> Result<OutputRef, ExecError> {
    persist_with_clock(cfg, session_id, output, now).await
}

async fn persist_with_clock(
    cfg: &OutputRetentionConfig,
    session_id: &str,
    output: CapturedOutput,
    clock: impl Fn() -> u64,
) -> Result<OutputRef, ExecError> {
    persist_with_io(cfg, session_id, output, clock, &SystemIo).await
}

#[async_trait::async_trait]
trait StoreIo: Sync {
    async fn remove_file(&self, path: &Path) -> std::io::Result<()>;
    // The deadline decision and commit rename form the final, non-yielding
    // section. No cleanup or other async filesystem work follows acceptance.
    fn commit(&self, pending: &Path, committed: &Path) -> std::io::Result<()>;
}
struct SystemIo;
#[async_trait::async_trait]
impl StoreIo for SystemIo {
    async fn remove_file(&self, path: &Path) -> std::io::Result<()> {
        tokio::fs::remove_file(path).await
    }
    fn commit(&self, pending: &Path, committed: &Path) -> std::io::Result<()> {
        std::fs::rename(pending, committed)
    }
}

async fn persist_with_io(
    cfg: &OutputRetentionConfig,
    session_id: &str,
    output: CapturedOutput,
    clock: impl Fn() -> u64,
    io: &impl StoreIo,
) -> Result<OutputRef, ExecError> {
    cfg.validate()?;
    if session_id.trim().is_empty() || session_id.len() > MAX_OWNER_BYTES {
        return Err(io_error("invalid retained output owner"));
    }
    if output.stdout.bytes.len() > cfg.max_stream_bytes
        || output.stderr.bytes.len() > cfg.max_stream_bytes
    {
        return Err(io_error("captured output exceeds max_stream_bytes"));
    }
    let reference = OutputRef {
        id: format!("out_{}", uuid::Uuid::new_v4()),
        // Reserve the largest serialized deadline before eviction. The final
        // deadline is assigned only after waiting for the lock and cleanup.
        expires_at: u64::MAX,
        stdout: output.stdout.info(),
        stderr: output.stderr.info(),
    };
    let mut stored = StoredOutput {
        owner: session_id.to_string(),
        reference,
        stdout_base64: STANDARD.encode(&output.stdout.bytes),
        stderr_base64: STANDARD.encode(&output.stderr.bytes),
    };
    let reserved = serde_json::to_vec(&stored).map_err(io_error)?.len() as u64;
    if reserved > MAX_RECORD_BYTES || reserved > cfg.max_total_bytes {
        return Err(io_error(
            "captured output exceeds record or total store budget; output was not retained",
        ));
    }
    let _guard = STORE_LOCK.lock().await;
    let dir = cfg.directory();
    recover_evictions(&dir, RecoveryMode::Save, io).await?;
    let victims = eviction_plan(&dir, cfg, reserved).await?;
    stored.reference.expires_at = clock().saturating_add(cfg.retention_secs);
    let payload = serde_json::to_vec(&stored).map_err(io_error)?;
    let pending = dir.join(format!("{}.tmp", stored.reference.id));
    let published = dir.join(format!("{}.json", stored.reference.id));
    let rollback = dir.join(format!("{}.evict", stored.reference.id));
    let committed = dir.join(format!("{}.committed", stored.reference.id));
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut did_publish = false;
    let result = async {
        let mut file = options.open(&pending).await.map_err(io_error)?;
        file.write_all(&payload).await.map_err(io_error)?;
        file.sync_all().await.map_err(io_error)?;
        drop(file);
        if clock() >= stored.reference.expires_at {
            return Err(io_error(
                "output expired before publication; command already completed",
            ));
        }
        // Stage live victims only after the replacement has been written and
        // synced. Renames preserve their bytes until publication succeeds.
        let mut builder = tokio::fs::DirBuilder::new();
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(&rollback).await.map_err(io_error)?;
        for path in &victims {
            tokio::fs::rename(path, rollback.join(path.file_name().unwrap()))
                .await
                .map_err(io_error)?;
        }
        tokio::fs::rename(&pending, &published)
            .await
            .map_err(io_error)?;
        did_publish = true;
        if clock() >= stored.reference.expires_at {
            return Err(io_error(
                "output expired before publication; command already completed",
            ));
        }
        // File presence is only a prepared replacement. This explicit state
        // transition records that its deadline was accepted. There is no await
        // between the last clock check, this rename and returning the reference.
        io.commit(&rollback, &committed).map_err(io_error)
    }
    .await;
    if let Err(error) = result {
        let _ = io.remove_file(&pending).await;
        // Restore victims before trying to remove the rejected candidate. Even
        // if that unlink fails, .evict can never be mistaken for a commit.
        if let Err(rollback_error) =
            rollback_transaction(&rollback, did_publish.then_some(published.as_path()), io).await
        {
            return Err(io_error(format!(
                "{}; rollback: {}",
                error.message, rollback_error.message
            )));
        }
        return Err(error);
    }
    // Leave the committed directory as evidence until a later operation can
    // delete its victims. In particular, do not wait for cleanup past the final
    // deadline decision, or erase evidence when a replacement later expires.
    Ok(stored.reference)
}

// Bounded reads are shared by recall and expiry cleanup. In particular, a
// corrupt file cannot turn a directory scan into an unbounded allocation.
async fn read_record(file: tokio::fs::File) -> Result<Vec<u8>, ExecError> {
    let metadata = file.metadata().await.map_err(io_error)?;
    if !metadata.is_file() || metadata.len() > MAX_RECORD_BYTES {
        return Err(io_error("invalid retained output record"));
    }
    use tokio::io::AsyncReadExt;
    let mut payload = Vec::new();
    file.take(MAX_RECORD_BYTES + 1)
        .read_to_end(&mut payload)
        .await
        .map_err(io_error)?;
    if payload.len() as u64 > MAX_RECORD_BYTES {
        return Err(io_error("invalid retained output record"));
    }
    Ok(payload)
}

fn record_options() -> tokio::fs::OpenOptions {
    let mut options = tokio::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    options
}

#[derive(Clone, Copy)]
enum RecoveryMode {
    Save,
    Recall,
}

// A .committed directory, not the replacement's .json file, is the commit
// decision. .evict always rolls back. This is also the conservative treatment
// for .evict remnants produced by older versions with ambiguous file markers.
async fn recover_evictions(
    dir: &Path,
    mode: RecoveryMode,
    io: &impl StoreIo,
) -> Result<(), ExecError> {
    let mut entries = tokio::fs::read_dir(dir).await.map_err(io_error)?;
    while let Some(entry) = entries.next_entry().await.map_err(io_error)? {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let (id, committed) = if let Some(id) = name.strip_suffix(".evict") {
            (id, false)
        } else if let Some(id) = name.strip_suffix(".committed") {
            (id, true)
        } else {
            continue;
        };
        if !valid_id(id) {
            continue;
        }
        let metadata = tokio::fs::symlink_metadata(entry.path())
            .await
            .map_err(io_error)?;
        if !metadata.is_dir() || metadata.is_symlink() {
            return Err(io_error("invalid retained output eviction directory"));
        }
        let result = if committed {
            recover_eviction(&entry.path(), true, io).await
        } else {
            rollback_transaction(&entry.path(), Some(&dir.join(format!("{id}.json"))), io).await
        };
        match result {
            Err(error) if committed && matches!(mode, RecoveryMode::Recall) => {
                // Cleanup cannot change committed visibility. Keep the state
                // directory until all deletions succeed, even after expiry.
                tracing::warn!(%error.message, "retained output eviction cleanup deferred");
            }
            result => result?,
        }
    }
    Ok(())
}

async fn remove_candidate(path: &Path, io: &impl StoreIo) -> Result<(), ExecError> {
    match io.remove_file(path).await {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error(error)),
    }
}

async fn rollback_transaction(
    rollback: &Path,
    candidate: Option<&Path>,
    io: &impl StoreIo,
) -> Result<(), ExecError> {
    // If preparation failed before creating the directory there are no victims
    // and no published candidate owned by this transaction.
    match tokio::fs::symlink_metadata(rollback).await {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_error(error)),
        Ok(metadata) if !metadata.is_dir() || metadata.is_symlink() => {
            return Err(io_error("invalid retained output rollback directory"));
        }
        Ok(_) => {}
    }
    recover_eviction(rollback, false, io).await?;
    if let Some(candidate) = candidate {
        remove_candidate(candidate, io).await?;
    }
    tokio::fs::remove_dir(rollback).await.map_err(io_error)
}

async fn recover_eviction(
    rollback: &Path,
    committed: bool,
    io: &impl StoreIo,
) -> Result<(), ExecError> {
    let mut entries = match tokio::fs::read_dir(rollback).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_error(error)),
    };
    while let Some(entry) = entries.next_entry().await.map_err(io_error)? {
        let name = entry.file_name();
        if !name
            .to_str()
            .and_then(|name| name.strip_suffix(".json"))
            .is_some_and(valid_id)
        {
            return Err(io_error("invalid staged retained output name"));
        }
        let metadata = tokio::fs::symlink_metadata(entry.path())
            .await
            .map_err(io_error)?;
        if !metadata.is_file() || metadata.is_symlink() {
            return Err(io_error("invalid staged retained output record"));
        }
        if committed {
            io.remove_file(&entry.path()).await.map_err(io_error)?;
        } else {
            let destination = rollback.parent().unwrap().join(name);
            match tokio::fs::symlink_metadata(&destination).await {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Ok(_) => return Err(io_error("retained output rollback destination exists")),
                Err(error) => return Err(io_error(error)),
            }
            tokio::fs::rename(entry.path(), destination)
                .await
                .map_err(io_error)?;
        }
    }
    if committed {
        tokio::fs::remove_dir(rollback).await.map_err(io_error)?;
    }
    Ok(())
}

// Shared by admission and recall: a future deadline alone cannot make a record
// readable. Check the full schema, owner/ID, raw lengths and base64 bodies.
fn parse_record(payload: &[u8], id: &str) -> Result<StoredOutput, ExecError> {
    let stored: StoredOutput = serde_json::from_slice(payload).map_err(io_error)?;
    if stored.owner.trim().is_empty()
        || stored.owner.len() > MAX_OWNER_BYTES
        || !valid_id(id)
        || stored.reference.id != id
    {
        return Err(io_error("invalid retained output metadata"));
    }
    for (encoded, info) in [
        (&stored.stdout_base64, &stored.reference.stdout),
        (&stored.stderr_base64, &stored.reference.stderr),
    ] {
        let bytes = STANDARD.decode(encoded).map_err(io_error)?;
        if bytes.len() > MAX_STREAM_BYTES
            || bytes.len() != info.bytes_stored
            || info.bytes_seen < info.bytes_stored as u64
        {
            return Err(io_error("invalid retained output stream"));
        }
    }
    Ok(stored)
}

async fn eviction_plan(
    dir: &Path,
    cfg: &OutputRetentionConfig,
    incoming: u64,
) -> Result<Vec<PathBuf>, ExecError> {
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
        // Temporary files have no published deadline and are cleaned separately.
        if name.ends_with(".tmp") {
            tokio::fs::remove_file(entry.path())
                .await
                .map_err(io_error)?;
            continue;
        }
        if metadata.len() > MAX_RECORD_BYTES {
            tokio::fs::remove_file(entry.path())
                .await
                .map_err(io_error)?;
            tracing::warn!(record = %name, "removed oversized retained output record");
            continue;
        }
        let payload = read_record(
            record_options()
                .open(entry.path())
                .await
                .map_err(io_error)?,
        )
        .await?;
        let record = match parse_record(&payload, id.unwrap()) {
            Ok(record) => record,
            Err(error) => {
                // A corrupt record is local damage, not a store-wide outage.
                // Only canonical regular records in this private store reach here.
                tokio::fs::remove_file(entry.path())
                    .await
                    .map_err(io_error)?;
                tracing::warn!(record = %name, ?error, "removed malformed retained output record");
                continue;
            }
        };
        if now() >= record.reference.expires_at {
            tokio::fs::remove_file(entry.path())
                .await
                .map_err(io_error)?;
        } else {
            total = total.saturating_add(metadata.len());
            retained.push((
                metadata.modified().map_err(io_error)?,
                entry.path(),
                metadata.len(),
            ));
        }
    }
    retained.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    let mut victims = Vec::new();
    for (_, path, bytes) in retained {
        if total.saturating_add(incoming) <= cfg.max_total_bytes {
            break;
        }
        victims.push(path);
        total = total.saturating_sub(bytes);
    }
    Ok(victims)
}

pub async fn recall(
    cfg: &OutputRetentionConfig,
    req: RecallRequest,
) -> Result<RecallResponse, ExecError> {
    recall_with_io(cfg, req, &SystemIo).await
}

async fn recall_with_io(
    cfg: &OutputRetentionConfig,
    req: RecallRequest,
    io: &impl StoreIo,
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
    let dir = cfg.directory();
    match recover_evictions(&dir, RecoveryMode::Recall, io).await {
        Ok(()) => {}
        Err(_) if !dir.exists() => {
            return Err(ExecError::new("S223", "unknown or evicted retained output"));
        }
        Err(error) => return Err(error),
    }
    let path = dir.join(format!("{}.json", req.id));
    let file = record_options().open(&path).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ExecError::new("S223", "unknown or evicted retained output")
        } else {
            io_error(e)
        }
    })?;
    let payload = read_record(file).await?;
    let stored = parse_record(&payload, &req.id)?;
    if stored.owner != session_id {
        return Err(ExecError::new("S223", "unknown or evicted retained output"));
    }
    if now() >= stored.reference.expires_at {
        io.remove_file(&path).await.map_err(io_error)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    fn captured(size: usize) -> CapturedOutput {
        let stream = || CapturedStream {
            bytes: vec![b'x'; size],
            bytes_seen: size as u64,
            read_failed: false,
        };
        CapturedOutput {
            stdout: stream(),
            stderr: stream(),
        }
    }

    #[tokio::test]
    async fn deadline_starts_after_lock_wait() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = OutputRetentionConfig {
            enabled: true,
            data_dir: dir.path().join("output").display().to_string(),
            retention_secs: 1,
            ..Default::default()
        };
        prepare(&cfg).await.unwrap();
        let guard = STORE_LOCK.lock().await;
        let clock = AtomicU64::new(100);
        let calls = AtomicUsize::new(0);
        let pending = persist_with_clock(&cfg, "s", captured(3), || {
            calls.fetch_add(1, Ordering::SeqCst);
            clock.load(Ordering::SeqCst)
        });
        tokio::pin!(pending);
        // Poll until blocked on STORE_LOCK, without a wall-clock sleep.
        tokio::select! {
            biased;
            _ = &mut pending => panic!("persist must wait for the held lock"),
            _ = tokio::task::yield_now() => {}
        }
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "deadline not assigned while waiting"
        );
        clock.store(200, Ordering::SeqCst);
        drop(guard);
        assert_eq!(pending.await.unwrap().expires_at, 201);
    }

    #[tokio::test]
    async fn crossing_deadline_before_or_after_rename_never_publishes_a_reference() {
        for expire_on_call in [1, 2] {
            let dir = tempfile::tempdir().unwrap();
            let cfg = OutputRetentionConfig {
                enabled: true,
                data_dir: dir.path().join("output").display().to_string(),
                retention_secs: 1,
                ..Default::default()
            };
            prepare(&cfg).await.unwrap();
            let calls = AtomicUsize::new(0);
            let error = persist_with_clock(&cfg, "s", captured(3), || {
                if calls.fetch_add(1, Ordering::SeqCst) >= expire_on_call {
                    101
                } else {
                    100
                }
            })
            .await
            .unwrap_err();
            assert!(error.message.contains("command already completed"));
            assert_eq!(std::fs::read_dir(cfg.directory()).unwrap().count(), 0);
        }
    }

    #[tokio::test]
    async fn failed_replacement_restores_live_records_before_and_after_publication() {
        for expire_on_call in [1, 2] {
            let dir = tempfile::tempdir().unwrap();
            let mut cfg = OutputRetentionConfig {
                enabled: true,
                data_dir: dir.path().join("output").display().to_string(),
                ..Default::default()
            };
            prepare(&cfg).await.unwrap();
            let old = persist(&cfg, "s", captured(400)).await.unwrap();
            let path = cfg.directory().join(format!("{}.json", old.id));
            let original = std::fs::read(&path).unwrap();
            cfg.max_total_bytes = original.len() as u64 + 32;
            let calls = AtomicUsize::new(0);
            let time = now();
            let error = persist_with_clock(&cfg, "s", captured(400), || {
                if calls.fetch_add(1, Ordering::SeqCst) >= expire_on_call {
                    time + cfg.retention_secs
                } else {
                    time
                }
            })
            .await
            .unwrap_err();
            assert!(error.message.contains("command already completed"));
            assert_eq!(std::fs::read(&path).unwrap(), original);
            assert_eq!(std::fs::read_dir(cfg.directory()).unwrap().count(), 1);
            // A later successful replacement still enforces capacity.
            let new = persist(&cfg, "s", captured(400)).await.unwrap();
            assert!(!path.exists());
            recover_evictions(&cfg.directory(), RecoveryMode::Save, &SystemIo)
                .await
                .unwrap();
            let entries = std::fs::read_dir(cfg.directory())
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].file_name(), format!("{}.json", new.id).as_str());
            assert!(entries[0].metadata().unwrap().len() <= cfg.max_total_bytes);
        }
    }

    #[tokio::test]
    async fn publication_io_failure_restores_staged_records() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = OutputRetentionConfig {
            enabled: true,
            data_dir: dir.path().join("output").display().to_string(),
            ..Default::default()
        };
        prepare(&cfg).await.unwrap();
        let old = persist(&cfg, "s", captured(400)).await.unwrap();
        let path = cfg.directory().join(format!("{}.json", old.id));
        let original = std::fs::read(&path).unwrap();
        cfg.max_total_bytes = original.len() as u64 + 32;
        let calls = AtomicUsize::new(0);
        let error = persist_with_clock(&cfg, "s", captured(400), || {
            if calls.fetch_add(1, Ordering::SeqCst) == 1 {
                // A directory at the destination forces rename to fail after
                // the old record has been moved into rollback storage.
                let pending = std::fs::read_dir(cfg.directory())
                    .unwrap()
                    .map(Result::unwrap)
                    .find(|e| e.path().extension().is_some_and(|x| x == "tmp"))
                    .unwrap();
                std::fs::create_dir(pending.path().with_extension("json")).unwrap();
            }
            now()
        })
        .await
        .unwrap_err();
        assert_eq!(error.code, "S216");
        assert_eq!(std::fs::read(path).unwrap(), original);
        assert!(
            !std::fs::read_dir(cfg.directory())
                .unwrap()
                .map(Result::unwrap)
                .any(|e| matches!(
                    e.path().extension().and_then(|x| x.to_str()),
                    Some("evict" | "tmp")
                ))
        );
    }

    #[tokio::test]
    async fn interrupted_eviction_is_restored_or_finished_from_publication_marker() {
        for committed in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let cfg = OutputRetentionConfig {
                enabled: true,
                data_dir: dir.path().join("output").display().to_string(),
                ..Default::default()
            };
            prepare(&cfg).await.unwrap();
            let old = persist(&cfg, "s", captured(3)).await.unwrap();
            let path = cfg.directory().join(format!("{}.json", old.id));
            let original = std::fs::read(&path).unwrap();
            let replacement = format!("out_{}", uuid::Uuid::new_v4());
            let suffix = if committed { "committed" } else { "evict" };
            let rollback = cfg.directory().join(format!("{replacement}.{suffix}"));
            std::fs::create_dir(&rollback).unwrap();
            std::fs::rename(&path, rollback.join(path.file_name().unwrap())).unwrap();
            if committed {
                std::fs::write(
                    cfg.directory().join(format!("{replacement}.json")),
                    &original,
                )
                .unwrap();
            }
            let _guard = STORE_LOCK.lock().await;
            recover_evictions(&cfg.directory(), RecoveryMode::Save, &SystemIo)
                .await
                .unwrap();
            assert!(!rollback.exists());
            assert_eq!(path.exists(), !committed);
            if !committed {
                assert_eq!(std::fs::read(&path).unwrap(), original);
            }
            // Recovery is idempotent.
            recover_evictions(&cfg.directory(), RecoveryMode::Save, &SystemIo)
                .await
                .unwrap();
        }
    }

    #[derive(Default)]
    struct FaultIo {
        denied: std::sync::Mutex<std::collections::BTreeSet<PathBuf>>,
        fail_commit: std::sync::atomic::AtomicBool,
        remove_calls: AtomicUsize,
    }
    #[async_trait::async_trait]
    impl StoreIo for FaultIo {
        async fn remove_file(&self, path: &Path) -> std::io::Result<()> {
            self.remove_calls.fetch_add(1, Ordering::SeqCst);
            if self.denied.lock().unwrap().contains(path) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "injected unlink failure",
                ));
            }
            tokio::fs::remove_file(path).await
        }
        fn commit(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            if self.fail_commit.load(Ordering::SeqCst) {
                return Err(std::io::Error::other("injected commit rename failure"));
            }
            SystemIo.commit(from, to)
        }
    }

    fn test_config(dir: &tempfile::TempDir) -> OutputRetentionConfig {
        OutputRetentionConfig {
            enabled: true,
            data_dir: dir.path().join("output").display().to_string(),
            ..Default::default()
        }
    }

    async fn read_as_owner(
        cfg: &OutputRetentionConfig,
        id: &str,
        io: &impl StoreIo,
    ) -> Result<RecallResponse, ExecError> {
        let context = iii_sdk::InvocationCtx {
            function_id: "shell::recall".into(),
            invocation_id: "test".into(),
            caller: None,
            activation: None,
            observe_depth: 0,
            metadata: Some(serde_json::json!({"__harness_session":"s"})),
            traceparent: None,
            baggage: None,
        };
        let request =
            serde_json::from_value(serde_json::json!({"id":id,"stream":"stdout"})).unwrap();
        iii_sdk::scope(Some(context), recall_with_io(cfg, request, io)).await
    }

    #[tokio::test]
    async fn aborted_replacement_cannot_commit_when_candidate_unlink_fails() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = test_config(&dir);
        prepare(&cfg).await.unwrap();
        let old = persist(&cfg, "s", captured(400)).await.unwrap();
        let path = cfg.directory().join(format!("{}.json", old.id));
        let original = std::fs::read(&path).unwrap();
        cfg.max_total_bytes = original.len() as u64 + 32;
        let io = FaultIo::default();
        let calls = AtomicUsize::new(0);
        let time = now();
        let error = persist_with_io(
            &cfg,
            "s",
            captured(400),
            || {
                if calls.fetch_add(1, Ordering::SeqCst) == 2 {
                    let candidate = std::fs::read_dir(cfg.directory())
                        .unwrap()
                        .map(Result::unwrap)
                        .find(|e| e.path().extension().is_some_and(|x| x == "json"))
                        .unwrap()
                        .path();
                    io.denied.lock().unwrap().insert(candidate);
                    time + cfg.retention_secs
                } else {
                    time
                }
            },
            &io,
        )
        .await
        .unwrap_err();
        assert!(error.message.contains("rollback"));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        // A retry while unlink still fails cannot turn .evict into a commit.
        assert!(
            recover_evictions(&cfg.directory(), RecoveryMode::Save, &io)
                .await
                .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), original);
        io.denied.lock().unwrap().clear();
        recover_evictions(&cfg.directory(), RecoveryMode::Save, &io)
            .await
            .unwrap();
        assert_eq!(
            read_as_owner(&cfg, &old.id, &io).await.unwrap().content,
            "x".repeat(400)
        );
        assert_eq!(std::fs::read_dir(cfg.directory()).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn committed_cleanup_failure_does_not_block_reads_or_erase_commit_evidence() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = test_config(&dir);
        prepare(&cfg).await.unwrap();
        let old = persist(&cfg, "s", captured(400)).await.unwrap();
        let other = persist(&cfg, "s", captured(3)).await.unwrap();
        let old_path = cfg.directory().join(format!("{}.json", old.id));
        std::fs::File::open(&old_path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(100)),
            )
            .unwrap();
        let other_path = cfg.directory().join(format!("{}.json", other.id));
        cfg.max_total_bytes = std::fs::metadata(&old_path).unwrap().len()
            + std::fs::metadata(&other_path).unwrap().len()
            + 32;
        let new = persist(&cfg, "s", captured(400)).await.unwrap();
        let committed = cfg.directory().join(format!("{}.committed", new.id));
        let staged = committed.join(old_path.file_name().unwrap());
        assert!(staged.exists());
        let io = FaultIo::default();
        io.denied.lock().unwrap().insert(staged.clone());
        assert_eq!(
            read_as_owner(&cfg, &new.id, &io).await.unwrap().content,
            "x".repeat(400)
        );
        assert_eq!(
            read_as_owner(&cfg, &other.id, &io).await.unwrap().content,
            "xxx"
        );
        // Expiring/removing the replacement cannot erase the commit decision.
        let new_path = cfg.directory().join(format!("{}.json", new.id));
        let mut value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&new_path).unwrap()).unwrap();
        value["reference"]["expires_at"] = serde_json::json!(0);
        std::fs::write(&new_path, serde_json::to_vec(&value).unwrap()).unwrap();
        assert_eq!(
            read_as_owner(&cfg, &new.id, &io).await.unwrap_err().code,
            "S224"
        );
        assert!(!new_path.exists());
        assert!(committed.exists());
        assert_eq!(
            read_as_owner(&cfg, &other.id, &io).await.unwrap().content,
            "xxx"
        );
        assert!(!old_path.exists());
        io.denied.lock().unwrap().clear();
        assert_eq!(
            read_as_owner(&cfg, &other.id, &io).await.unwrap().content,
            "xxx"
        );
        assert!(!committed.exists());
        assert!(!old_path.exists());
    }

    #[tokio::test]
    async fn interrupted_unaccepted_publication_restores_live_victims_even_with_candidate_present()
    {
        for expired in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let cfg = test_config(&dir);
            prepare(&cfg).await.unwrap();
            let old = persist(&cfg, "s", captured(3)).await.unwrap();
            recover_evictions(&cfg.directory(), RecoveryMode::Save, &SystemIo)
                .await
                .unwrap();
            let old_path = cfg.directory().join(format!("{}.json", old.id));
            let id = format!("out_{}", uuid::Uuid::new_v4());
            let prepared = cfg.directory().join(format!("{id}.evict"));
            std::fs::create_dir(&prepared).unwrap();
            let mut value: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&old_path).unwrap()).unwrap();
            value["reference"]["id"] = serde_json::json!(id);
            if expired {
                value["reference"]["expires_at"] = serde_json::json!(0);
            }
            let candidate = cfg.directory().join(format!("{id}.json"));
            std::fs::write(&candidate, serde_json::to_vec(&value).unwrap()).unwrap();
            std::fs::rename(&old_path, prepared.join(old_path.file_name().unwrap())).unwrap();
            assert_eq!(
                read_as_owner(&cfg, &old.id, &SystemIo)
                    .await
                    .unwrap()
                    .content,
                "xxx"
            );
            assert!(!candidate.exists());
            assert!(!prepared.exists());
        }
    }

    #[tokio::test]
    async fn commit_rename_failure_restores_victims_and_success_performs_no_cleanup() {
        for fail_commit in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let mut cfg = test_config(&dir);
            prepare(&cfg).await.unwrap();
            let old = persist(&cfg, "s", captured(400)).await.unwrap();
            let old_path = cfg.directory().join(format!("{}.json", old.id));
            cfg.max_total_bytes = std::fs::metadata(&old_path).unwrap().len() + 32;
            let io = FaultIo::default();
            io.fail_commit.store(fail_commit, Ordering::SeqCst);
            let result = persist_with_io(&cfg, "s", captured(400), now, &io).await;
            if fail_commit {
                assert!(result.unwrap_err().message.contains("commit rename"));
                assert_eq!(
                    read_as_owner(&cfg, &old.id, &SystemIo)
                        .await
                        .unwrap()
                        .content,
                    "x".repeat(400)
                );
            } else {
                let new = result.unwrap();
                assert_eq!(
                    io.remove_calls.load(Ordering::SeqCst),
                    0,
                    "no deletion in successful save's final path"
                );
                let committed = cfg.directory().join(format!("{}.committed", new.id));
                assert!(committed.join(old_path.file_name().unwrap()).exists());
                assert_eq!(
                    read_as_owner(&cfg, &new.id, &SystemIo)
                        .await
                        .unwrap()
                        .content,
                    "x".repeat(400)
                );
                assert!(!committed.exists());
            }
        }
    }

    #[test]
    fn serialized_record_bound_covers_maximum_metadata_and_separate_padding() {
        let info = StreamInfo {
            bytes_seen: u64::MAX,
            bytes_stored: MAX_STREAM_BYTES,
            incomplete: false,
        };
        let record = StoredOutput {
            owner: "\u{0001}".repeat(MAX_OWNER_BYTES),
            reference: OutputRef {
                id: format!("out_{}", uuid::Uuid::nil()),
                expires_at: u64::MAX,
                stdout: info.clone(),
                stderr: info,
            },
            stdout_base64: String::new(),
            stderr_base64: String::new(),
        };
        let metadata = serde_json::to_vec(&record).unwrap().len() as u64;
        let encoded_stream = (MAX_STREAM_BYTES as u64).div_ceil(3) * 4;
        let maximum = metadata + 2 * encoded_stream;
        assert!(maximum <= MAX_RECORD_BYTES);
        let old_bound = (MAX_STREAM_BYTES as u64 * 2).div_ceil(3) * 4 + 16384;
        assert!(
            maximum > old_bound,
            "fixture must expose the old read bound"
        );
        for len in [1, 2, 3, 4, MAX_STREAM_BYTES] {
            assert_eq!(
                STANDARD.encode(vec![0; len]).len() as u64,
                (len as u64).div_ceil(3) * 4
            );
        }
    }
}
