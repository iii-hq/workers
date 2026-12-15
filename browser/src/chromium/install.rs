//! `browser::chromium::install`: download Chrome for Testing into the
//! install dir in the background, reporting progress as calls of
//! `browser::on-chromium-install-progress`.
//!
//! Steps: read the Chrome for Testing "last known good" manifest, take the
//! Stable channel's `chrome` build for this platform, stream the zip to a
//! `.partial` file, unpack it into a staging folder, run the binary with
//! `--version` (missing shared libraries show up here), then rename the
//! staging folder to `<install dir>/<version>/` and point `current.json` at
//! it. Nothing outside the install dir is touched, and a Chrome the person
//! installs later still wins (the resolver puts system installs first).
//!
//! One job per worker process (a second call while one runs returns that
//! job), plus a lock file in the install dir so two workers sharing a cache
//! never unpack into each other.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{CurrentInstall, cft_executable, is_executable, read_current, write_current};
use crate::events::{Emitter, EventKind};
use crate::session::now_ms;

/// Chrome for Testing's "last known good" versions, with download URLs.
pub const MANIFEST_URL: &str = "https://googlechromelabs.github.io/chrome-for-testing/last-known-good-versions-with-downloads.json";
/// Points the installer at a mirror of [`MANIFEST_URL`].
pub const MANIFEST_URL_ENV: &str = "III_BROWSER_CFT_MANIFEST_URL";
pub(crate) const LOCK_FILE: &str = ".install.lock";
/// No bytes for this long and the download is declared stalled.
const CHUNK_TIMEOUT: Duration = Duration::from_secs(60);
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(30);
/// First start of a fresh binary can be slow (disk cache, Gatekeeper).
const VERIFY_TIMEOUT: Duration = Duration::from_secs(60);
/// Progress events are spaced at least this far apart...
const EMIT_INTERVAL: Duration = Duration::from_millis(250);
/// ...and, without a known total, at least this many bytes apart.
const EMIT_BYTES_UNKNOWN_TOTAL: u64 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// Reading the Chrome for Testing manifest.
    Resolving,
    /// Streaming the zip; `bytes_done`/`bytes_total` are download bytes.
    Downloading,
    /// Unpacking; `bytes_done`/`bytes_total` are unpacked bytes.
    Extracting,
    /// Running the new binary with `--version`.
    Verifying,
    /// Installed; `path` and `version` are set.
    Done,
    /// Stopped; `error` (and maybe `hint`) say why.
    Failed,
}

impl Phase {
    pub fn is_terminal(self) -> bool {
        matches!(self, Phase::Done | Phase::Failed)
    }
}

/// `browser::on-chromium-install-progress` — one install job moved: a new
/// phase, or about 1 % more bytes (at most every 250 ms). Also the `job`
/// field of `browser::chromium::status`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InstallProgress {
    pub job_id: String,
    pub phase: Phase,
    /// Chrome for Testing version being installed, once known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Bytes downloaded (downloading) or unpacked (extracting) so far.
    pub bytes_done: u64,
    /// Total for `bytes_done`, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_total: Option<u64>,
    /// The installed binary (done).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// What went wrong (failed).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// How to fix it, when known (failed) — e.g. the system packages a
    /// Linux machine is missing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    pub timestamp: i64,
}

impl InstallProgress {
    fn new(job_id: String) -> Self {
        Self {
            job_id,
            phase: Phase::Resolving,
            version: None,
            bytes_done: 0,
            bytes_total: None,
            path: None,
            error: None,
            hint: None,
            timestamp: now_ms(),
        }
    }
}

/// The latest state of this process's install job (running or finished).
static JOB: Mutex<Option<InstallProgress>> = Mutex::new(None);

fn job_slot() -> std::sync::MutexGuard<'static, Option<InstallProgress>> {
    JOB.lock().unwrap_or_else(|p| p.into_inner())
}

/// This process's most recent install job, if any.
pub fn latest_job() -> Option<InstallProgress> {
    job_slot().clone()
}

/// What [`start`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    /// A new job is running in the background.
    Started(String),
    /// A job was already running; this is its id.
    Running(String),
}

/// Start an install job for `platform` (a Chrome for Testing platform), or
/// return the one already running. Returns at once; progress arrives as
/// events and in [`latest_job`].
pub fn start(emitter: Arc<Emitter>, platform: &'static str, force: bool) -> Start {
    match claim_job() {
        Err(running) => Start::Running(running),
        Ok(first) => {
            let job_id = first.job_id.clone();
            let reporter = Reporter {
                emitter,
                state: first,
                last_emit: None,
                last_emit_bytes: 0,
            };
            tokio::spawn(run(reporter, super::install_dir(), platform, force));
            Start::Started(job_id)
        }
    }
}

/// Takes the job slot: a new job's first state, or the id of the job that
/// is already running (so concurrent callers share one).
fn claim_job() -> Result<InstallProgress, String> {
    let mut slot = job_slot();
    if let Some(job) = slot.as_ref().filter(|j| !j.phase.is_terminal()) {
        return Err(job.job_id.clone());
    }
    let simple = uuid::Uuid::new_v4().simple().to_string();
    let first = InstallProgress::new(format!("chromium-{}", &simple[..12]));
    *slot = Some(first.clone());
    Ok(first)
}

/// The emitter the first-use install reports progress through: set once by
/// the session manager, so every path that needs Chromium (a session,
/// `browser::dynamic-fetch`) reaches the same install without carrying one.
static EMITTER: std::sync::OnceLock<Arc<Emitter>> = std::sync::OnceLock::new();

pub fn set_emitter(emitter: Arc<Emitter>) {
    let _ = EMITTER.set(emitter);
}

/// How long a session start waits for the first-use install on iii cloud
/// before answering "installing, retry after [`RETRY_AFTER_SECS`]".
const FIRST_USE_WAIT: Duration = Duration::from_secs(15);
pub const RETRY_AFTER_SECS: u64 = 30;
/// Start of the error when another worker (maybe another pod on the shared
/// volume) holds the install lock.
const INSTALL_BUSY: &str = "another browser worker";

/// After a failed first-use install, the next call may start a new one once
/// this long has passed (never more than one automatic attempt per
/// cooldown); it doubles with each consecutive failure up to
/// [`RETRY_COOLDOWN_MAX`] and resets on success.
const RETRY_COOLDOWN: Duration = Duration::from_secs(60);
const RETRY_COOLDOWN_MAX: Duration = Duration::from_secs(30 * 60);
/// Consecutive failed installs of this process (busy locks excluded).
static FAILURES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn cooldown() -> Duration {
    let n = FAILURES.load(std::sync::atomic::Ordering::Relaxed).max(1);
    RETRY_COOLDOWN
        .saturating_mul(2u32.saturating_pow((n - 1).min(16)))
        .min(RETRY_COOLDOWN_MAX)
}

/// Seconds left of the cooldown that started when `job` failed.
fn cooldown_left(job: &InstallProgress) -> Option<u64> {
    let cooldown = cooldown().as_millis() as i64;
    let age = (now_ms() - job.timestamp).max(0);
    (age < cooldown).then(|| ((cooldown - age) as u64).div_ceil(1000))
}

fn install_failed(job: &InstallProgress) -> String {
    let retry = match cooldown_left(job) {
        Some(s) => format!("retrying on the next call after {s} s, or call"),
        None => "call".to_string(),
    };
    format!(
        "{}: installing Chromium failed: {}{}; {retry} browser::chromium::install now",
        super::MISSING_CODE,
        job.error.clone().unwrap_or_default(),
        job.hint
            .as_ref()
            .map(|h| format!(" ({h})"))
            .unwrap_or_default()
    )
}

/// The one place that turns "no Chromium" into a usable one. Everything that
/// needs a browser (`browser::sessions::start`, `browser::dynamic-fetch`)
/// calls it after its own resolve missed.
///
/// iii cloud only: installs Chromium on first use (kept on the project
/// volume) instead of failing with `chromium_missing`. Concurrent first calls
/// share one job. Holds up to [`FIRST_USE_WAIT`], under the 30 s default call
/// timeout, then answers `chromium_installing` with a retry hint. Elsewhere,
/// or with `executable` configured, it is the plain missing error.
pub async fn ensure(cfg: &crate::config::WorkerConfig) -> Result<super::Resolved, String> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let not_cloud = !cfg.executable.is_empty() || !super::on_iii_cloud();
    let platform = super::cft_platform(os, arch);
    ensure_with(
        cfg,
        platform.is_some() && !not_cloud,
        FIRST_USE_WAIT,
        || {
            let emitter = EMITTER.get().cloned();
            match (emitter, platform) {
                (Some(emitter), Some(platform)) => {
                    if let Start::Started(_) = start(emitter, platform, false) {
                        tracing::info!(
                            "no Chromium on iii cloud: installing it on first use (about a minute)"
                        );
                    }
                }
                _ => tracing::warn!("first-use Chromium install has no emitter; not started"),
            }
        },
        || super::resolve_executable(cfg),
    )
    .await
}

/// [`ensure`] with the install start and the resolver passed in.
async fn ensure_with(
    cfg: &crate::config::WorkerConfig,
    first_use: bool,
    wait: Duration,
    begin: impl FnOnce(),
    resolve: impl Fn() -> Option<super::Resolved>,
) -> Result<super::Resolved, String> {
    let missing = || super::missing_error(cfg);
    if !first_use {
        return resolve().ok_or_else(missing);
    }
    // Chromium may be there already (another pod installed it, or an earlier
    // failure of this one was transient): that wins over any old job state.
    if let Some(found) = resolve() {
        return Ok(found);
    }
    // A failed install is not retried by every later call (each would
    // download and unpack again): inside the cooldown they get the failure;
    // after it the next call starts one new job (concurrent calls share it).
    // A lock held by another pod is not a failure: that one is installing.
    if let Some(job) = latest_job()
        .filter(|j| j.phase == Phase::Failed && !is_busy(j) && cooldown_left(j).is_some())
    {
        return Err(install_failed(&job));
    }
    begin();
    let deadline = Instant::now() + wait;
    loop {
        if let Some(found) = resolve() {
            return Ok(found);
        }
        match latest_job() {
            Some(job) if job.phase == Phase::Failed && !is_busy(&job) => {
                return Err(install_failed(&job));
            }
            // Done between the resolve above and this read: look once more.
            Some(job) if job.phase == Phase::Done => return resolve().ok_or_else(missing),
            _ => {}
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "{}: installing Chromium for this environment's first browser session (about a \
                 minute); retry after {RETRY_AFTER_SECS} s. Progress: browser::chromium::status",
                super::INSTALLING_CODE
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn is_busy(job: &InstallProgress) -> bool {
    job.error
        .as_deref()
        .is_some_and(|e| e.starts_with(INSTALL_BUSY))
}

/// Leftovers younger than this may belong to a live install on a volume that
/// does not honour the lock.
const LEFTOVER_MIN_AGE: Duration = Duration::from_secs(10 * 60);

/// Removes what an interrupted install left in `dir` and is at least
/// `min_age` old. Called with the install lock held, so no live job owns
/// any of it.
fn clean_leftovers(dir: &Path, min_age: Duration) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let stale = name.starts_with(".staging-")
            || name.starts_with(".old-")
            || (name.starts_with(".chrome-")
                && (name.ends_with(".zip.partial") || name.ends_with(".zip")));
        let old_enough = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age >= min_age));
        if stale && old_enough {
            let path = entry.path();
            let _ = if path.is_dir() {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
        }
    }
}

/// Whether a byte-progress update is worth an event: at least
/// [`EMIT_INTERVAL`] since the last one, and about 1 % of the total (1 MiB
/// when the total is unknown) more bytes.
pub fn should_emit(since_last: Duration, last_bytes: u64, bytes: u64, total: Option<u64>) -> bool {
    if since_last < EMIT_INTERVAL {
        return false;
    }
    let step = match total {
        Some(total) if total > 0 => (total / 100).max(1),
        _ => EMIT_BYTES_UNKNOWN_TOTAL,
    };
    bytes.saturating_sub(last_bytes) >= step
}

/// Keeps the job slot current and paces the events.
struct Reporter {
    emitter: Arc<Emitter>,
    state: InstallProgress,
    last_emit: Option<Instant>,
    last_emit_bytes: u64,
}

impl Reporter {
    fn store(&mut self) {
        self.state.timestamp = now_ms();
        *job_slot() = Some(self.state.clone());
    }

    async fn publish(&mut self) {
        self.store();
        self.last_emit = Some(Instant::now());
        self.last_emit_bytes = self.state.bytes_done;
        // Not a session event: it belongs to no tab.
        self.emitter
            .emit(EventKind::ChromiumInstallProgress, "", &self.state)
            .await;
    }

    /// Enter `phase`; always an event.
    async fn phase(&mut self, phase: Phase) {
        self.state.phase = phase;
        self.state.bytes_done = 0;
        self.state.bytes_total = None;
        self.publish().await;
    }

    /// Byte progress within the current phase; an event when it moved
    /// enough (see [`should_emit`]).
    async fn bytes(&mut self, done: u64, total: Option<u64>) {
        self.state.bytes_done = done;
        self.state.bytes_total = total;
        let since = self.last_emit.map(|t| t.elapsed()).unwrap_or(Duration::MAX);
        if should_emit(since, self.last_emit_bytes, done, total) {
            self.publish().await;
        } else {
            self.store();
        }
    }
}

/// Why a job failed, plus how to fix it when we know.
#[derive(Debug)]
struct Failure {
    error: String,
    hint: Option<String>,
}

impl From<String> for Failure {
    fn from(error: String) -> Self {
        Self { error, hint: None }
    }
}

async fn run(mut rep: Reporter, dir: PathBuf, platform: &'static str, force: bool) {
    rep.publish().await;
    match install(&mut rep, &dir, platform, force).await {
        Ok(path) => {
            rep.state.path = Some(path.display().to_string());
            FAILURES.store(0, std::sync::atomic::Ordering::Relaxed);
            rep.phase(Phase::Done).await;
            tracing::info!(
                version = rep.state.version.as_deref().unwrap_or(""),
                path = %path.display(),
                "chromium installed"
            );
        }
        Err(failure) => {
            tracing::warn!(error = %failure.error, "chromium install failed");
            rep.state.error = Some(failure.error);
            rep.state.hint = failure.hint;
            if !is_busy(&rep.state) {
                FAILURES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            rep.phase(Phase::Failed).await;
        }
    }
}

/// Removes what a failed job leaves behind (the partial download, the
/// staging folder) unless disarmed.
struct Cleanup(Vec<PathBuf>);

impl Drop for Cleanup {
    fn drop(&mut self) {
        for path in &self.0 {
            if path.is_dir() {
                let _ = std::fs::remove_dir_all(path);
            } else {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

async fn install(
    rep: &mut Reporter,
    dir: &Path,
    platform: &'static str,
    force: bool,
) -> Result<PathBuf, Failure> {
    let rel = cft_executable(platform)
        .ok_or_else(|| format!("no Chrome for Testing build for platform {platform}"))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let _lock = InstallLock::acquire(dir)?;
    if super::on_iii_cloud() {
        clean_leftovers(dir, LEFTOVER_MIN_AGE);
    }
    let client = http_client()?;

    let manifest_url = std::env::var(MANIFEST_URL_ENV).unwrap_or_else(|_| MANIFEST_URL.to_string());
    let manifest = fetch_manifest(&client, &manifest_url).await?;
    let pick = pick_download(&manifest, platform)?;
    rep.state.version = Some(pick.version.clone());
    if !force {
        let installed = read_current(dir)
            .filter(|c| c.version == pick.version)
            .and_then(|c| c.executable_path(dir))
            .filter(|p| is_executable(p));
        if let Some(path) = installed {
            return Ok(path);
        }
    }

    rep.phase(Phase::Downloading).await;
    let partial = dir.join(format!(".chrome-{}-{platform}.zip.partial", pick.version));
    let zip_path = dir.join(format!(".chrome-{}-{platform}.zip", pick.version));
    let staging = dir.join(format!(".staging-{}", rep.state.job_id));
    let mut cleanup = Cleanup(vec![partial.clone(), zip_path.clone(), staging.clone()]);
    download(&client, &pick.url, &partial, rep).await?;
    tokio::fs::rename(&partial, &zip_path)
        .await
        .map_err(|e| format!("cannot finish the download: {e}"))?;

    rep.phase(Phase::Extracting).await;
    let _ = std::fs::remove_dir_all(&staging);
    extract(&zip_path, &staging, rep).await?;

    rep.phase(Phase::Verifying).await;
    let staged_exe = staging.join(rel);
    verify(&staged_exe, &staging).await?;

    // Commit: the staging folder becomes `<dir>/<version>/` in one rename.
    let dest = dir.join(&pick.version);
    if dest.exists() {
        let old = dir.join(format!(".old-{}", rep.state.job_id));
        std::fs::rename(&dest, &old)
            .map_err(|e| format!("cannot replace {}: {e}", dest.display()))?;
        cleanup.0.push(old);
    }
    std::fs::rename(&staging, &dest)
        .map_err(|e| format!("cannot move Chromium into {}: {e}", dest.display()))?;
    write_current(
        dir,
        &CurrentInstall {
            version: pick.version.clone(),
            platform: platform.to_string(),
            executable: rel.to_string(),
            installed_at: now_ms(),
        },
    )
    .map_err(|e| {
        format!(
            "cannot write {}: {e}",
            dir.join(super::CURRENT_FILE).display()
        )
    })?;
    // The zip, the staging folder (now renamed away) and any replaced
    // version go; dropping `cleanup` removes whatever is still there.
    drop(cleanup);
    Ok(dest.join(rel))
}

// ---------------------------------------------------------------------------
// Manifest
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct Manifest {
    channels: std::collections::HashMap<String, Channel>,
}

#[derive(Deserialize)]
struct Channel {
    version: String,
    #[serde(default)]
    downloads: Downloads,
}

#[derive(Deserialize, Default)]
struct Downloads {
    #[serde(default)]
    chrome: Vec<Download>,
}

#[derive(Deserialize)]
struct Download {
    platform: String,
    url: String,
}

/// The build to install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub version: String,
    pub url: String,
}

/// The Stable channel's full `chrome` build (not the headless shell) for
/// `platform`, from the "last known good versions with downloads" JSON.
pub fn pick_download(manifest: &str, platform: &str) -> Result<Pick, String> {
    let manifest: Manifest = serde_json::from_str(manifest)
        .map_err(|e| format!("the Chrome for Testing manifest is not what we expect: {e}"))?;
    let stable = manifest
        .channels
        .get("Stable")
        .ok_or("the Chrome for Testing manifest has no Stable channel")?;
    let valid_version = !stable.version.is_empty()
        && stable
            .version
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.')
        && !stable.version.starts_with('.');
    if !valid_version {
        return Err(format!(
            "the Chrome for Testing manifest names an odd version '{}'",
            stable.version
        ));
    }
    let download = stable
        .downloads
        .chrome
        .iter()
        .find(|d| d.platform == platform)
        .ok_or_else(|| format!("Chrome for Testing has no {platform} build of Stable"))?;
    if !download.url.starts_with("https://") {
        return Err(format!(
            "refusing a non-https Chrome for Testing download: {}",
            download.url
        ));
    }
    Ok(Pick {
        version: stable.version.clone(),
        url: download.url.clone(),
    })
}

// ---------------------------------------------------------------------------
// Network — a plain client: this is the worker fetching its own dependency
// from a fixed public host, not a page fetch, so the SSRF-guarded fetch
// client does not apply.
// ---------------------------------------------------------------------------

pub(crate) fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("iii-browser-worker/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| format!("cannot build an HTTP client: {e}"))
}

async fn fetch_manifest(client: &reqwest::Client, url: &str) -> Result<String, String> {
    let response = client
        .get(url)
        .timeout(MANIFEST_TIMEOUT)
        .send()
        .await
        .map_err(|e| format!("cannot reach Chrome for Testing ({url}): {e}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "Chrome for Testing answered HTTP {} for {url}",
            response.status()
        ));
    }
    response
        .text()
        .await
        .map_err(|e| format!("cannot read the Chrome for Testing manifest: {e}"))
}

async fn download(
    client: &reqwest::Client,
    url: &str,
    partial: &Path,
    rep: &mut Reporter,
) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;

    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("download failed: {e}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "download failed: HTTP {} from {url}",
            response.status()
        ));
    }
    let total = response.content_length();
    let mut file = tokio::fs::File::create(partial)
        .await
        .map_err(|e| format!("cannot write {}: {e}", partial.display()))?;
    let mut done = 0u64;
    rep.bytes(0, total).await;
    loop {
        let chunk = match tokio::time::timeout(CHUNK_TIMEOUT, response.chunk()).await {
            Err(_) => {
                return Err(format!(
                    "download stalled: no data for {} s",
                    CHUNK_TIMEOUT.as_secs()
                ));
            }
            Ok(Err(e)) => return Err(format!("download interrupted: {e}")),
            Ok(Ok(None)) => break,
            Ok(Ok(Some(chunk))) => chunk,
        };
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("cannot write {}: {e}", partial.display()))?;
        done += chunk.len() as u64;
        rep.bytes(done, total).await;
    }
    file.flush()
        .await
        .map_err(|e| format!("cannot write {}: {e}", partial.display()))?;
    if let Some(total) = total
        && done != total
    {
        return Err(format!("download incomplete: got {done} of {total} bytes"));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Unpacking
// ---------------------------------------------------------------------------

/// macOS: `ditto` keeps the `.app` bundle's symlinks and signature intact.
#[cfg(target_os = "macos")]
async fn extract(zip: &Path, dest: &Path, _rep: &mut Reporter) -> Result<(), String> {
    std::fs::create_dir_all(dest).map_err(|e| format!("cannot create {}: {e}", dest.display()))?;
    let output = tokio::process::Command::new("/usr/bin/ditto")
        .arg("-x")
        .arg("-k")
        .arg(zip)
        .arg(dest)
        .output()
        .await
        .map_err(|e| format!("cannot run ditto: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "unpacking failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
async fn extract(zip: &Path, dest: &Path, rep: &mut Reporter) -> Result<(), String> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(u64, u64)>();
    let (zip, dest) = (zip.to_path_buf(), dest.to_path_buf());
    let task = tokio::task::spawn_blocking(move || {
        extract_zip(&zip, &dest, |done, total| {
            let _ = tx.send((done, total));
        })
    });
    // Ends when the blocking task drops its sender.
    while let Some((done, total)) = rx.recv().await {
        rep.bytes(done, Some(total)).await;
    }
    task.await.map_err(|e| format!("unpacking stopped: {e}"))?
}

/// Unpack `zip` into `dest`, keeping Unix modes (and relative symlinks that
/// stay inside `dest`). `progress(done, total)` gets unpacked bytes after
/// each file. Blocking.
pub fn extract_zip(
    zip: &Path,
    dest: &Path,
    mut progress: impl FnMut(u64, u64),
) -> Result<(), String> {
    let file =
        std::fs::File::open(zip).map_err(|e| format!("cannot open {}: {e}", zip.display()))?;
    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(file))
        .map_err(|e| format!("the download is not a valid zip: {e}"))?;
    let total: u64 = (0..archive.len())
        .filter_map(|i| archive.by_index_raw(i).ok().map(|f| f.size()))
        .sum();
    std::fs::create_dir_all(dest).map_err(|e| format!("cannot create {}: {e}", dest.display()))?;
    let mut done = 0u64;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("cannot read the zip: {e}"))?;
        let rel = entry
            .enclosed_name()
            .ok_or_else(|| format!("refusing an unsafe path in the zip: entry {i}"))?;
        let out = dest.join(&rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out)
                .map_err(|e| format!("cannot create {}: {e}", out.display()))?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        if entry.is_symlink() {
            let mut target = String::new();
            std::io::Read::read_to_string(&mut entry, &mut target)
                .map_err(|e| format!("cannot read a link in the zip: {e}"))?;
            write_symlink(&target, &out, &rel)?;
            continue;
        }
        let mut writer = std::fs::File::create(&out)
            .map_err(|e| format!("cannot write {}: {e}", out.display()))?;
        std::io::copy(&mut entry, &mut writer)
            .map_err(|e| format!("cannot unpack {}: {e}", rel.display()))?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode & 0o7777))
                .map_err(|e| format!("cannot set the mode of {}: {e}", out.display()))?;
        }
        done += entry.size();
        progress(done, total);
    }
    Ok(())
}

/// A symlink from the zip, only when it is relative and stays inside the
/// archive's root (`rel` is the link's own path inside it).
fn write_symlink(target: &str, out: &Path, rel: &Path) -> Result<(), String> {
    let target_path = Path::new(target);
    let depth = rel.components().count().saturating_sub(1) as isize;
    let mut level = depth;
    let mut escapes = target_path.is_absolute();
    for component in target_path.components() {
        match component {
            std::path::Component::ParentDir => level -= 1,
            std::path::Component::Normal(_) => level += 1,
            std::path::Component::CurDir => {}
            _ => escapes = true,
        }
        if level < 0 {
            escapes = true;
        }
    }
    if escapes {
        return Err(format!(
            "refusing a link that leaves the archive: {} -> {target}",
            rel.display()
        ));
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target_path, out)
            .map_err(|e| format!("cannot create link {}: {e}", out.display()))
    }
    #[cfg(not(unix))]
    {
        let _ = out;
        Err(format!(
            "the archive contains a symlink this platform cannot unpack: {}",
            rel.display()
        ))
    }
}

// ---------------------------------------------------------------------------
// Verification
// ---------------------------------------------------------------------------

async fn verify(exe: &Path, root: &Path) -> Result<String, Failure> {
    if !is_executable(exe) {
        return Err(format!(
            "the download did not contain a runnable Chromium at {}",
            exe.display()
        )
        .into());
    }
    let run = tokio::process::Command::new(exe)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = match tokio::time::timeout(VERIFY_TIMEOUT, run).await {
        Err(_) => {
            return Err(format!(
                "the new Chromium did not answer `--version` within {} s",
                VERIFY_TIMEOUT.as_secs()
            )
            .into());
        }
        Ok(Err(e)) => return Err(format!("the new Chromium does not start: {e}").into()),
        Ok(Ok(output)) => output,
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout.lines().next().unwrap_or("").trim().to_string();
    if output.status.success() && !line.is_empty() {
        return Ok(line);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let libraries = missing_libraries(&stderr);
    let deb_deps = ["chrome-linux64", "chrome-linux-arm64"]
        .iter()
        .find_map(|dir| std::fs::read_to_string(root.join(dir).join("deb.deps")).ok());
    let detail = stderr.lines().next().unwrap_or("").trim();
    Err(Failure {
        error: if libraries.is_empty() {
            format!(
                "the new Chromium does not start ({}){}",
                output.status,
                if detail.is_empty() {
                    String::new()
                } else {
                    format!(": {detail}")
                }
            )
        } else {
            format!(
                "the new Chromium does not start: this machine is missing {}",
                libraries.join(", ")
            )
        },
        hint: dependency_hint(&libraries, deb_deps.as_deref()),
    })
}

/// Shared libraries the dynamic loader could not find, from a failed run's
/// stderr (`error while loading shared libraries: libnss3.so: ...`).
pub fn missing_libraries(stderr: &str) -> Vec<String> {
    const NEEDLE: &str = "error while loading shared libraries: ";
    let mut out: Vec<String> = Vec::new();
    for line in stderr.lines() {
        if let Some(rest) = line.split(NEEDLE).nth(1) {
            let lib = rest.split(':').next().unwrap_or("").trim();
            if !lib.is_empty() && !out.iter().any(|l| l == lib) {
                out.push(lib.to_string());
            }
        }
    }
    out
}

/// Debian package names from a Chrome for Testing `deb.deps` file (one
/// dependency per line, `name (>= version)`, alternatives split by `|` —
/// the first alternative is taken).
pub fn deb_packages(deb_deps: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in deb_deps.lines() {
        let first = line.split('|').next().unwrap_or("").trim();
        let name = first
            .split(|c: char| c.is_whitespace() || c == '(')
            .next()
            .unwrap_or("")
            .trim();
        let plausible = !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '+' | '.' | ':'));
        if plausible && !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
    }
    out
}

/// Nobody can `apt-get` inside an iii cloud container.
fn cloud_dependency_hint(libraries: &[String]) -> String {
    format!(
        "Chromium needs system libraries this environment's image does not have ({}); they \
         cannot be installed from a running iii cloud container, so set the worker config \
         `executable` to a browser that works here, or ask for an image that includes them.",
        libraries.join(", ")
    )
}

/// What to tell a person whose new Chromium cannot load its libraries.
pub fn dependency_hint(libraries: &[String], deb_deps: Option<&str>) -> Option<String> {
    if libraries.is_empty() {
        return None;
    }
    if super::on_iii_cloud() {
        return Some(cloud_dependency_hint(libraries));
    }
    let packages = deb_deps.map(deb_packages).unwrap_or_default();
    Some(if packages.is_empty() {
        "Install your distribution's Chromium dependencies (on Debian/Ubuntu, `sudo apt install \
         chromium` pulls them in, or run `npx playwright install-deps chromium`), then try again."
            .to_string()
    } else {
        format!(
            "Chromium needs system libraries this machine does not have. On Debian/Ubuntu, \
             install them with `sudo apt-get install -y {}` (or install `chromium` from your \
             distribution instead), then try again.",
            packages.join(" ")
        )
    })
}

// ---------------------------------------------------------------------------
// Cross-process lock
// ---------------------------------------------------------------------------

/// An OS lock (`flock` / `LockFileEx`) on `<install dir>/.install.lock`,
/// whose file also names the holder's pid for the error message. The kernel
/// drops the lock when its holder exits or crashes, so there is no stale
/// lock to reclaim, and the file itself is never removed (removing it would
/// let two workers lock two different files of the same name).
pub(crate) struct InstallLock(#[allow(dead_code)] std::fs::File);

impl InstallLock {
    /// The lock, or an error naming the worker that holds it.
    pub(crate) fn acquire(dir: &Path) -> Result<Self, String> {
        Self::try_acquire(dir)?.ok_or_else(|| {
            let holder = std::fs::read_to_string(dir.join(LOCK_FILE)).unwrap_or_default();
            format!(
                "{INSTALL_BUSY} (pid {}) is installing into {} right now; wait for it \
                 to finish",
                holder.trim(),
                dir.display()
            )
        })
    }

    /// The lock, `None` while another process holds it, or an error when
    /// the lock file cannot be opened.
    pub(crate) fn try_acquire(dir: &Path) -> Result<Option<Self>, String> {
        use std::io::Write;
        let path = dir.join(LOCK_FILE);
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(e)) => {
                return Err(format!("cannot lock {}: {e}", path.display()));
            }
        }
        let _ = file.set_len(0);
        let _ = writeln!(file, "{}", std::process::id());
        Ok(Some(Self(file)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"{
      "timestamp": "2026-10-01T09:01:20.000Z",
      "channels": {
        "Stable": {
          "channel": "Stable",
          "version": "141.0.7390.54",
          "revision": "1509326",
          "downloads": {
            "chrome": [
              {"platform": "linux-arm64", "url": "https://storage.googleapis.com/chrome-for-testing-public/141.0.7390.54/linux-arm64/chrome-linux-arm64.zip"},
              {"platform": "linux64", "url": "https://storage.googleapis.com/chrome-for-testing-public/141.0.7390.54/linux64/chrome-linux64.zip"},
              {"platform": "mac-arm64", "url": "https://storage.googleapis.com/chrome-for-testing-public/141.0.7390.54/mac-arm64/chrome-mac-arm64.zip"},
              {"platform": "mac-x64", "url": "https://storage.googleapis.com/chrome-for-testing-public/141.0.7390.54/mac-x64/chrome-mac-x64.zip"},
              {"platform": "win32", "url": "https://storage.googleapis.com/chrome-for-testing-public/141.0.7390.54/win32/chrome-win32.zip"},
              {"platform": "win64", "url": "https://storage.googleapis.com/chrome-for-testing-public/141.0.7390.54/win64/chrome-win64.zip"}
            ],
            "chrome-headless-shell": [
              {"platform": "linux64", "url": "https://storage.googleapis.com/chrome-for-testing-public/141.0.7390.54/linux64/chrome-headless-shell-linux64.zip"}
            ]
          }
        },
        "Beta": {
          "channel": "Beta",
          "version": "142.0.7444.3",
          "revision": "1522585",
          "downloads": {
            "chrome": [
              {"platform": "linux64", "url": "https://storage.googleapis.com/chrome-for-testing-public/142.0.7444.3/linux64/chrome-linux64.zip"}
            ]
          }
        }
      }
    }"#;

    #[test]
    fn picks_the_stable_full_chrome_build_for_each_platform() {
        let pick = pick_download(FIXTURE, "linux64").unwrap();
        assert_eq!(pick.version, "141.0.7390.54");
        assert!(
            pick.url.ends_with("/linux64/chrome-linux64.zip"),
            "{}",
            pick.url
        );
        for platform in ["linux-arm64", "mac-arm64", "mac-x64", "win64"] {
            let pick = pick_download(FIXTURE, platform).unwrap();
            assert!(
                pick.url
                    .contains(&format!("/{platform}/chrome-{platform}.zip"))
            );
        }
        let missing = pick_download(FIXTURE, "freebsd64").unwrap_err();
        assert!(missing.contains("freebsd64"), "{missing}");
    }

    #[test]
    fn manifest_problems_are_reported_not_panicked() {
        assert!(pick_download("not json", "linux64").is_err());
        assert!(
            pick_download(r#"{"channels":{}}"#, "linux64")
                .unwrap_err()
                .contains("Stable")
        );
        let odd_version = r#"{"channels":{"Stable":{"version":"../../x","downloads":{"chrome":[{"platform":"linux64","url":"https://x/y.zip"}]}}}}"#;
        assert!(
            pick_download(odd_version, "linux64")
                .unwrap_err()
                .contains("odd version")
        );
        let http = r#"{"channels":{"Stable":{"version":"1.2.3","downloads":{"chrome":[{"platform":"linux64","url":"http://x/y.zip"}]}}}}"#;
        assert!(
            pick_download(http, "linux64")
                .unwrap_err()
                .contains("non-https")
        );
    }

    #[test]
    fn progress_is_paced_by_time_and_bytes() {
        let total = Some(170_000_000);
        let quarter = Duration::from_millis(250);
        assert!(!should_emit(
            Duration::from_millis(100),
            0,
            100_000_000,
            total
        ));
        assert!(!should_emit(quarter, 0, 1_000_000, total));
        assert!(should_emit(quarter, 0, 1_700_000, total));
        assert!(should_emit(Duration::MAX, 0, 1_700_000, total));
        assert!(!should_emit(quarter, 0, 500_000, None));
        assert!(should_emit(quarter, 0, 2 << 20, None));
    }

    #[test]
    fn progress_payload_shape() {
        let mut p = InstallProgress::new("chromium-abc".to_string());
        p.phase = Phase::Downloading;
        p.bytes_done = 10;
        p.bytes_total = Some(100);
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(v["phase"], "downloading");
        assert_eq!(v["job_id"], "chromium-abc");
        assert_eq!(v["bytes_total"], 100);
        assert!(v.get("error").is_none());
        assert!(Phase::Done.is_terminal() && Phase::Failed.is_terminal());
        assert!(!Phase::Verifying.is_terminal());
    }

    #[test]
    fn library_hints_come_from_the_loader_error_and_deb_deps() {
        let stderr = "/tmp/x/chrome: error while loading shared libraries: libnss3.so: cannot \
                      open shared object file: No such file or directory\n";
        let libs = missing_libraries(stderr);
        assert_eq!(libs, vec!["libnss3.so".to_string()]);
        let deb = "libasound2 (>= 1.0.17)\nlibatk-bridge2.0-0 (>= 2.5.3)\nlibc6 (>= 2.17)\n\
                   libgbm1 (>= 17.1.0~rc2) | libgbm1-hwe\nlibnss3 (>= 3.35)\nlibnss3 (>= 3.35)\n";
        assert_eq!(
            deb_packages(deb),
            [
                "libasound2",
                "libatk-bridge2.0-0",
                "libc6",
                "libgbm1",
                "libnss3"
            ]
        );
        let hint = dependency_hint(&libs, Some(deb)).unwrap();
        assert!(
            hint.contains("sudo apt-get install -y libasound2"),
            "{hint}"
        );
        assert!(
            dependency_hint(&libs, None)
                .unwrap()
                .contains("install-deps")
        );
        assert_eq!(dependency_hint(&[], Some(deb)), None);
    }

    fn tmp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "browser-install-{tag}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn extract_keeps_modes_and_reports_progress() {
        use std::io::Write;
        let dir = tmp_dir("extract");
        let zip_path = dir.join("chrome.zip");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut w = zip::ZipWriter::new(file);
            let exec = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .unix_permissions(0o755);
            w.add_directory("chrome-linux64/", exec).unwrap();
            w.start_file("chrome-linux64/chrome", exec).unwrap();
            w.write_all(b"#!/bin/sh\necho 'Google Chrome for Testing 1.2.3'\n")
                .unwrap();
            let data = zip::write::SimpleFileOptions::default().unix_permissions(0o644);
            w.start_file("chrome-linux64/deb.deps", data).unwrap();
            w.write_all(b"libnss3 (>= 3.35)\n").unwrap();
            w.finish().unwrap();
        }
        let out = dir.join("out");
        let mut seen = Vec::new();
        extract_zip(&zip_path, &out, |done, total| seen.push((done, total))).unwrap();
        let exe = out.join("chrome-linux64/chrome");
        assert!(exe.is_file());
        assert!(is_executable(&exe));
        assert_eq!(seen.len(), 2);
        assert_eq!(seen.last().unwrap().0, seen.last().unwrap().1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn extract_refuses_paths_that_escape() {
        use std::io::Write;
        let dir = tmp_dir("escape");
        let zip_path = dir.join("evil.zip");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut w = zip::ZipWriter::new(file);
            w.start_file("../evil", zip::write::SimpleFileOptions::default())
                .unwrap();
            w.write_all(b"x").unwrap();
            w.finish().unwrap();
        }
        let err = extract_zip(&zip_path, &dir.join("out"), |_, _| {}).unwrap_err();
        assert!(err.contains("unsafe path"), "{err}");
        assert!(!dir.join("evil").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn symlinks_must_stay_inside_the_archive() {
        let rel = Path::new("a/b/link");
        let out = std::env::temp_dir().join("never-created-link");
        assert!(write_symlink("/etc/passwd", &out, rel).is_err());
        assert!(write_symlink("../../../x", &out, rel).is_err());
    }

    #[test]
    fn install_lock_is_exclusive_and_released_on_drop() {
        let dir = tmp_dir("lock");
        // A leftover from a crashed worker (or the older pid-file lock) is
        // just a file: nothing holds it, so it is taken at once.
        std::fs::write(dir.join(LOCK_FILE), "12345\n").unwrap();
        let first = InstallLock::acquire(&dir).unwrap();
        let pid = std::fs::read_to_string(dir.join(LOCK_FILE)).unwrap();
        assert_eq!(pid.trim(), std::process::id().to_string());
        // A second open file is a second holder, even in this process.
        assert!(InstallLock::try_acquire(&dir).unwrap().is_none());
        assert!(
            InstallLock::acquire(&dir)
                .err()
                .unwrap()
                .contains("another browser worker")
        );
        drop(first);
        drop(InstallLock::acquire(&dir).unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }

    // The job slot is process-wide; these tests take turns with it.
    static SLOT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    async fn slot_guard() -> tokio::sync::MutexGuard<'static, ()> {
        let g = SLOT.lock().await;
        *job_slot() = None;
        FAILURES.store(0, std::sync::atomic::Ordering::Relaxed);
        g
    }

    fn found() -> super::super::Resolved {
        super::super::Resolved {
            path: PathBuf::from("/project/data/cache/iii/browser/chrome/x/chrome"),
            source: super::super::Source::Managed,
        }
    }

    fn failed(error: &str) -> InstallProgress {
        let mut job = InstallProgress::new("chromium-test".to_string());
        job.phase = Phase::Failed;
        job.error = Some(error.to_string());
        job
    }

    #[tokio::test]
    async fn concurrent_first_calls_share_one_job() {
        let _g = slot_guard().await;
        let first = claim_job().expect("the first call starts a job");
        let second = claim_job().expect_err("the second joins the running one");
        assert_eq!(second, first.job_id);
        // Once it is over, the next call may start a new one.
        job_slot().as_mut().unwrap().phase = Phase::Done;
        assert!(claim_job().is_ok());
    }

    #[tokio::test]
    async fn a_failed_job_gives_its_message_and_is_not_downloaded_again() {
        let _g = slot_guard().await;
        *job_slot() = Some(failed("missing libglib-2.0.so.0"));
        let mut begun = false;
        let err = ensure_with(
            &crate::config::WorkerConfig::default(),
            true,
            Duration::from_millis(50),
            || begun = true,
            || None,
        )
        .await
        .err()
        .unwrap();
        assert!(!begun, "no new download after a failure");
        assert!(err.starts_with(super::super::MISSING_CODE), "{err}");
        assert!(err.contains("libglib-2.0.so.0"), "{err}");
        assert!(err.contains("browser::chromium::install"), "{err}");
        assert!(err.contains("retrying on the next call after"), "{err}");
    }

    #[tokio::test]
    async fn after_the_cooldown_one_call_starts_one_new_job() {
        let _g = slot_guard().await;
        let mut old = failed("504 from the download host");
        old.timestamp = now_ms() - 61_000;
        *job_slot() = Some(old);
        let starts = std::cell::Cell::new(0);
        let cfg = crate::config::WorkerConfig::default();
        let begin = || {
            starts.set(starts.get() + 1);
            claim_job().unwrap();
            // The new job fails at once: its own cooldown starts now.
            *job_slot() = Some(failed("504 again"));
        };
        let err = ensure_with(&cfg, true, Duration::from_secs(2), begin, || None)
            .await
            .err()
            .unwrap();
        assert_eq!(starts.get(), 1);
        assert!(err.contains("504 again"), "{err}");
        assert!(err.contains("retrying on the next call after"), "{err}");
        // Right after, inside the cooldown: no second download.
        let err = ensure_with(
            &cfg,
            true,
            Duration::from_millis(50),
            || starts.set(9),
            || None,
        )
        .await
        .err()
        .unwrap();
        assert_eq!(starts.get(), 1);
        assert!(err.contains("retrying on the next call after"), "{err}");
    }

    #[tokio::test]
    async fn the_deadline_becomes_chromium_installing_with_a_retry_hint() {
        let _g = slot_guard().await;
        let mut job = InstallProgress::new("chromium-test".to_string());
        job.phase = Phase::Downloading;
        *job_slot() = Some(job);
        let err = ensure_with(
            &crate::config::WorkerConfig::default(),
            true,
            Duration::from_millis(250),
            || {},
            || None,
        )
        .await
        .err()
        .unwrap();
        assert!(err.starts_with(super::super::INSTALLING_CODE), "{err}");
        assert!(
            err.contains(&format!("retry after {RETRY_AFTER_SECS} s")),
            "{err}"
        );
    }

    #[tokio::test]
    async fn another_pod_holding_the_lock_is_installing_not_missing() {
        let _g = slot_guard().await;
        let busy = failed(&format!(
            "{INSTALL_BUSY} (pid 9) is installing into /x right now"
        ));
        *job_slot() = Some(busy);
        let polls = std::sync::atomic::AtomicUsize::new(0);
        // Its install lands while we wait: the resolver then finds Chromium.
        let got = ensure_with(
            &crate::config::WorkerConfig::default(),
            true,
            Duration::from_secs(5),
            || {},
            || (polls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 2).then(found),
        )
        .await;
        assert!(got.is_ok(), "{got:?}");
        // And if it does not land in time, the answer is installing.
        let err = ensure_with(
            &crate::config::WorkerConfig::default(),
            true,
            Duration::from_millis(250),
            || {},
            || None,
        )
        .await
        .err()
        .unwrap();
        assert!(err.starts_with(super::super::INSTALLING_CODE), "{err}");
    }

    #[tokio::test]
    async fn off_cloud_it_is_the_plain_missing_error() {
        let _g = slot_guard().await;
        let mut begun = false;
        let err = ensure_with(
            &crate::config::WorkerConfig::default(),
            false,
            Duration::from_millis(50),
            || begun = true,
            || None,
        )
        .await
        .err()
        .unwrap();
        assert!(!begun);
        // Exactly main's error, ADE advice included, and no job was touched.
        assert_eq!(
            err,
            super::super::missing_error(&crate::config::WorkerConfig::default())
        );
        assert!(err.contains("Set up the harness"), "{err}");
        assert!(latest_job().is_none());
    }

    #[tokio::test]
    async fn ensure_off_cloud_never_starts_an_install() {
        let _g = slot_guard().await;
        // No III_CLOUD here: a machine without any Chromium gets main's
        // error, and one with a Chromium gets it; either way no job exists.
        let cfg = crate::config::WorkerConfig::default();
        if let Err(e) = ensure(&cfg).await {
            assert_eq!(e, super::super::missing_error(&cfg));
        }
        assert!(latest_job().is_none());
    }

    #[tokio::test]
    async fn the_cooldown_doubles_per_failure_up_to_thirty_minutes() {
        use std::sync::atomic::Ordering::Relaxed;
        let _g = slot_guard().await;
        let secs = |n| {
            FAILURES.store(n, Relaxed);
            cooldown().as_secs()
        };
        assert_eq!([secs(0), secs(1), secs(2), secs(3)], [60, 60, 120, 240]);
        assert_eq!([secs(6), secs(7), secs(1000)], [1800, 1800, 1800]);
        // Two failures in a row: a 90 s old failure is still inside 120 s.
        FAILURES.store(2, Relaxed);
        let mut job = failed("504");
        job.timestamp = now_ms() - 90_000;
        assert!(cooldown_left(&job).is_some());
        FAILURES.store(1, Relaxed);
        assert!(cooldown_left(&job).is_none());
    }

    #[test]
    fn on_cloud_the_dependency_hint_has_no_sudo() {
        let hint = cloud_dependency_hint(&["libnss3.so".to_string()]);
        assert!(hint.contains("libnss3.so"), "{hint}");
        assert!(!hint.contains("sudo") && !hint.contains("apt"), "{hint}");
    }

    #[test]
    fn leftovers_of_an_interrupted_install_are_cleaned() {
        let dir = std::env::temp_dir().join(format!("browser-clean-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join(".staging-chromium-abc/x")).unwrap();
        std::fs::create_dir_all(dir.join(".old-chromium-abc/y")).unwrap();
        std::fs::write(dir.join(".chrome-1-linux64.zip.partial"), b"p").unwrap();
        std::fs::write(dir.join(".chrome-1-linux64.zip"), b"z").unwrap();
        std::fs::create_dir_all(dir.join("141.0.1")).unwrap();
        std::fs::write(dir.join("current.json"), b"{}").unwrap();
        std::fs::write(dir.join(LOCK_FILE), b"1").unwrap();
        // Fresh entries may belong to a live install: kept.
        clean_leftovers(&dir, LEFTOVER_MIN_AGE);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 7);
        clean_leftovers(&dir, Duration::ZERO);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, [LOCK_FILE, "141.0.1", "current.json"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
