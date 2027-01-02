//! Builds a `chromium_provider` named, in the browser's own cache:
//! `<cache root>/provided/<worker>/<build id>/`.
//!
//! A build is downloaded once, with the headers its provider gave, and kept
//! only when the archive's SHA-256 is the one the provider named. It is
//! unpacked into a staging folder beside its target (a single top-level
//! folder in the archive is taken as its root, as browser vendors pack
//! them), its executable is checked, and the staging folder becomes
//! `<build id>/` in one rename, with `.provided.json` recording the archive
//! hash it was checked against. `current` and `previous` name the last two
//! builds installed or reused; other builds are removed after an install, except one a
//! process of this user still executes (Linux, where `/proc` says so;
//! elsewhere nothing is removed).
//!
//! One download per build at a time in this process (later callers wait for
//! the same one, and it finishes even when they give up), plus the install
//! lock file, so two workers sharing a cache never unpack into each other.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use futures::FutureExt;
use futures::future::{BoxFuture, Shared};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::install::{Cleanup, InstallLock, extract_zip, link_escapes, resolves_inside};
use super::is_executable;
use super::provider::{ArchiveFormat, Build, MAX_ARCHIVE_BYTES, is_loopback};

/// The record beside a build's files.
pub const MARKER: &str = ".provided.json";
const CURRENT: &str = "current";
const PREVIOUS: &str = "previous";
/// How long the network may take: a request's answer, the gap between two
/// chunks, and the whole download.
#[derive(Debug, Clone, Copy)]
pub struct Timings {
    pub send: Duration,
    pub chunk: Duration,
    pub deadline: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            send: Duration::from_secs(60),
            chunk: Duration::from_secs(60),
            deadline: Duration::from_secs(30 * 60),
        }
    }
}

/// A build whose install failed is not tried again for this long: each
/// launch meanwhile falls back at once instead of downloading it again.
const FAILED_FOR: Duration = Duration::from_secs(10 * 60);
/// Redirects followed for one download.
const MAX_REDIRECTS: usize = 10;
/// Most bytes an archive may unpack to.
const MAX_UNPACKED_BYTES: u64 = 8 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    pub id: String,
    pub sha256: String,
    pub executable: String,
    pub installed_at: i64,
}

/// `<cache root>/provided`.
pub fn root() -> PathBuf {
    super::cache_root().join("provided")
}

/// Where `worker`'s builds are kept.
pub fn dir_for(root: &Path, worker: &str) -> PathBuf {
    root.join(worker)
}

type Install = Shared<BoxFuture<'static, Result<PathBuf, String>>>;

/// An install is one build: its folder, the hash it is held to and the
/// executable it answers with (a folder's marker holds one, so two callers
/// naming different executables in the same build never share an answer).
type Key = (PathBuf, String, String);

static RUNNING: LazyLock<Mutex<HashMap<Key, Install>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Installs that failed lately, and why.
static FAILED: LazyLock<Mutex<HashMap<Key, (std::time::Instant, String)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Takes an install off [`RUNNING`] when its task ends, by panic too.
struct Finished(Key);

impl Drop for Finished {
    fn drop(&mut self) {
        RUNNING
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.0);
    }
}

/// The executable of `build`, downloading and checking it first when it is
/// not installed. Errors are the browser's own words: never a header value.
pub async fn ensure(root: PathBuf, worker: String, build: Build) -> Result<PathBuf, String> {
    ensure_with(root, worker, build, Timings::default()).await
}

/// [`ensure`] with the network's time limits given.
pub async fn ensure_with(
    root: PathBuf,
    worker: String,
    build: Build,
    timings: Timings,
) -> Result<PathBuf, String> {
    let key: Key = (
        dir_for(&root, &worker).join(&build.id),
        build.sha256.clone(),
        build.executable.clone(),
    );
    // On disk already (another worker sharing the cache installed it): a
    // failure remembered here no longer stands in its way.
    let on_disk = installed(&key.0, &build).is_some();
    if let Some((at, why)) = FAILED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&key)
        .filter(|(at, _)| !on_disk && at.elapsed() < FAILED_FOR)
    {
        return Err(format!(
            "{why} (not tried again for {} more minutes)",
            (FAILED_FOR.saturating_sub(at.elapsed()).as_secs() / 60) + 1
        ));
    }
    let install = {
        let mut running = RUNNING.lock().unwrap_or_else(|p| p.into_inner());
        running
            .entry(key.clone())
            .or_insert_with(|| {
                // The install runs to its end whoever waits for it, and takes
                // itself off the list when its task ends (this lock is held
                // until the entry is in, so it cannot go first).
                let finished = Finished(key.clone());
                let failed = key.clone();
                let task = tokio::spawn(async move {
                    let _finished = finished;
                    let result = install(root, worker, build, timings).await;
                    if let Err(why) = &result {
                        FAILED
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .insert(failed, (std::time::Instant::now(), why.clone()));
                    }
                    result
                });
                async move {
                    task.await
                        .unwrap_or_else(|e| Err(format!("the install stopped: {e}")))
                }
                .boxed()
                .shared()
            })
            .clone()
    };
    install.await
}

async fn install(
    root: PathBuf,
    worker: String,
    build: Build,
    timings: Timings,
) -> Result<PathBuf, String> {
    let dir = dir_for(&root, &worker);
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let _lock = wait_for_lock(&dir).await?;
    remove_leftovers(&dir);
    let dest = dir.join(&build.id);
    if let Some(exe) = installed(&dest, &build) {
        mark_current(&dir, &build.id)?;
        return Ok(exe);
    }
    // Off Linux the worker cannot tell which builds are running, so a folder of
    // this id that does not hold this build is never replaced: said before
    // anything is downloaded.
    if !cfg!(target_os = "linux") && dest.exists() {
        return Err(format!(
            "{} does not hold the build {} as checked, and this worker cannot tell whether it \
             is running; remove it to have the build installed again",
            dest.display(),
            build.id
        ));
    }
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let partial = dir.join(format!(".{}.{nonce}.partial", build.id));
    let staging = dir.join(format!(".staging-{nonce}"));
    let mut cleanup = Cleanup(vec![partial.clone(), staging.clone()]);
    download(&build, &partial, timings).await?;
    let (archive, unpack_to, format) = (partial.clone(), staging.clone(), build.format);
    tokio::task::spawn_blocking(move || unpack(&archive, &unpack_to, format))
        .await
        .map_err(|e| format!("unpacking stopped: {e}"))??;
    let tree = single_root(&staging)?;
    check_links(&tree)?;
    let exe = tree.join(&build.executable);
    if !is_executable(&exe) {
        return Err(format!(
            "the build {} holds no executable file at {}",
            build.id, build.executable
        ));
    }
    let marker = Marker {
        id: build.id.clone(),
        sha256: build.sha256.clone(),
        executable: build.executable.clone(),
        installed_at: crate::session::now_ms(),
    };
    let json = serde_json::to_vec_pretty(&marker).map_err(|e| e.to_string())?;
    // A new file, never through anything the archive put at that name.
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tree.join(MARKER))
        .and_then(|mut file| std::io::Write::write_all(&mut file, &json))
        .map_err(|e| format!("cannot record the build's check: {e}"))?;
    // A folder of that id that failed its check (changed on disk, or another
    // hash under the same id) goes aside first, then away with the cleanup;
    // never one a process still runs.
    if dest.exists() {
        if running_builds(Path::new("/proc"), &dir).contains(&build.id) {
            return Err(format!(
                "{} does not hold the build {} as checked and is still running; nothing \
                 was replaced",
                dest.display(),
                build.id
            ));
        }
        let stale = dir.join(format!(".stale-{nonce}"));
        std::fs::rename(&dest, &stale)
            .map_err(|e| format!("cannot replace {}: {e}", dest.display()))?;
        cleanup.0.push(stale);
    }
    std::fs::rename(&tree, &dest)
        .map_err(|e| format!("cannot move the build into {}: {e}", dest.display()))?;
    drop(cleanup);
    mark_current(&dir, &build.id)?;
    prune(&dir);
    tracing::info!(worker = %worker, build = %build.id, "provided chromium installed");
    Ok(dest.join(&build.executable))
}

/// What an install that was killed part way left: a partial download, a
/// staging or set-aside folder. Called with the install lock held, so none
/// of it belongs to an install still running.
fn remove_leftovers(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let left = name.starts_with(".staging-")
            || name.starts_with(".stale-")
            || (name.starts_with('.') && name.ends_with(".partial"));
        if !left {
            continue;
        }
        let path = entry.path();
        let _ = if path.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
    }
}

/// The lock, waiting while another worker sharing the cache installs.
async fn wait_for_lock(dir: &Path) -> Result<InstallLock, String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30 * 60);
    loop {
        if let Some(lock) = InstallLock::try_acquire(dir)? {
            return Ok(lock);
        }
        if tokio::time::Instant::now() >= deadline {
            return InstallLock::acquire(dir);
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// `dest`'s executable when it holds `build` as checked before: its marker
/// names the same archive hash and executable, and the executable is there.
pub fn installed(dest: &Path, build: &Build) -> Option<PathBuf> {
    let raw = std::fs::read(dest.join(MARKER)).ok()?;
    let marker: Marker = serde_json::from_slice(&raw).ok()?;
    let exe = dest.join(&build.executable);
    (marker.id == build.id
        && marker.sha256 == build.sha256
        && marker.executable == build.executable
        && is_executable(&exe))
    .then_some(exe)
}

/// `current` names `id`, and `previous` what `current` named before.
fn mark_current(dir: &Path, id: &str) -> Result<(), String> {
    let before = read_name(dir, CURRENT);
    if before.as_deref() == Some(id) {
        return Ok(());
    }
    if let Some(before) = before {
        write_name(dir, PREVIOUS, &before)?;
    }
    write_name(dir, CURRENT, id)
}

pub fn read_name(dir: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(name))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn write_name(dir: &Path, name: &str, id: &str) -> Result<(), String> {
    let tmp = dir.join(format!(".{name}.new"));
    std::fs::write(&tmp, id).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, dir.join(name))
        .map_err(|e| format!("cannot write {}: {e}", dir.join(name).display()))
}

/// A client of its own: redirects are followed by hand (see [`fetch`]), no
/// Referer is sent, and nothing is decompressed, so the bytes hashed are the
/// archive's own.
fn download_client(url: &url::Url) -> Result<reqwest::Client, String> {
    let builder = reqwest::Client::builder();
    // A loopback build never goes through a proxy the environment names.
    let builder = if is_loopback(url) {
        builder.no_proxy()
    } else {
        builder
    };
    builder
        .user_agent(concat!("iii-browser-worker/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .referer(false)
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
        .build()
        .map_err(|e| format!("cannot build an HTTP client: {e}"))
}

/// Why a redirect from `from` to `to` is not followed, if it is not: it
/// leaves https, or goes to plain http anywhere but loopback.
fn redirect_refused(from: &url::Url, to: &url::Url) -> Option<&'static str> {
    match to.scheme() {
        "https" => None,
        "http" if from.scheme() == "https" => Some("redirected off https"),
        "http" if is_loopback(to) => None,
        "http" => Some("redirected to plain http off this machine"),
        _ => Some("redirected to another scheme"),
    }
}

/// Send the build's request, following redirects by hand: the provider's
/// headers go only to the build URL's own origin, never to a host it
/// redirects to (a storage host's signed URL needs none).
async fn fetch(build: &Build, send: Duration) -> Result<reqwest::Response, String> {
    let mut url = build.url.clone();
    for _ in 0..=MAX_REDIRECTS {
        // Each hop's own client: a loopback hop goes direct, any other the
        // way the environment says.
        let client = download_client(&url)?;
        let mut request = client.get(url.clone());
        if url.origin() == build.url.origin() {
            for (name, value) in &build.headers {
                let mut value =
                    reqwest::header::HeaderValue::from_str(value.expose()).map_err(|_| {
                        format!("the build {}'s header {name} is not sendable", build.id)
                    })?;
                value.set_sensitive(true);
                request = request.header(name.as_str(), value);
            }
        }
        // The client's message could carry the URL's query, which may be
        // signed: only its kind.
        let response = match tokio::time::timeout(send, request.send()).await {
            Err(_) => return Err(format!("the build {} did not answer", build.id)),
            Ok(Err(e)) => {
                let kind = if e.is_connect() {
                    "cannot connect"
                } else {
                    "request failed"
                };
                return Err(format!("the build {} did not download ({kind})", build.id));
            }
            Ok(Ok(response)) => response,
        };
        if !response.status().is_redirection() {
            return Ok(response);
        }
        let next = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|location| location.to_str().ok())
            .and_then(|location| url.join(location).ok())
            .ok_or_else(|| format!("the build {} redirected nowhere", build.id))?;
        if let Some(why) = redirect_refused(&url, &next) {
            return Err(format!("the build {} {why}; nothing was kept", build.id));
        }
        url = next;
    }
    Err(format!(
        "the build {} redirected more than {MAX_REDIRECTS} times",
        build.id
    ))
}

async fn download(build: &Build, partial: &Path, timings: Timings) -> Result<(), String> {
    tokio::time::timeout(timings.deadline, download_within(build, partial, timings))
        .await
        .unwrap_or_else(|_| {
            Err(format!(
                "the build {} took more than {} s to download",
                build.id,
                timings.deadline.as_secs()
            ))
        })
}

async fn download_within(build: &Build, partial: &Path, timings: Timings) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;

    let mut response = fetch(build, timings.send).await?;
    if !response.status().is_success() {
        return Err(format!(
            "the build {} did not download: HTTP {}",
            build.id,
            response.status().as_u16()
        ));
    }
    if response
        .content_length()
        .is_some_and(|n| n > MAX_ARCHIVE_BYTES)
    {
        return Err(format!(
            "the build {} is larger than {} MiB",
            build.id,
            MAX_ARCHIVE_BYTES >> 20
        ));
    }
    let mut file = tokio::fs::File::create(partial)
        .await
        .map_err(|e| format!("cannot write {}: {e}", partial.display()))?;
    let mut hasher = Sha256::new();
    let mut done = 0u64;
    loop {
        let chunk = match tokio::time::timeout(timings.chunk, response.chunk()).await {
            Err(_) => {
                return Err(format!(
                    "the build {} stalled: no data for {} s",
                    build.id,
                    timings.chunk.as_secs()
                ));
            }
            Ok(Err(_)) => return Err(format!("the build {}'s download was interrupted", build.id)),
            Ok(Ok(None)) => break,
            Ok(Ok(Some(chunk))) => chunk,
        };
        done += chunk.len() as u64;
        if done > MAX_ARCHIVE_BYTES {
            return Err(format!(
                "the build {} is larger than {} MiB",
                build.id,
                MAX_ARCHIVE_BYTES >> 20
            ));
        }
        hasher.update(&chunk);
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("cannot write {}: {e}", partial.display()))?;
    }
    file.flush()
        .await
        .map_err(|e| format!("cannot write {}: {e}", partial.display()))?;
    let got = hex(&hasher.finalize());
    if got != build.sha256 {
        return Err(format!(
            "the build {} hashes to {got}, not the {} its provider named; nothing was kept",
            build.id, build.sha256
        ));
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unpack(archive: &Path, dest: &Path, format: ArchiveFormat) -> Result<(), String> {
    match format {
        ArchiveFormat::Zip => {
            zip_within_cap(archive)?;
            extract_zip(archive, dest, |_, _| {})
        }
        ArchiveFormat::TarGz => unpack_tar_gz(archive, dest),
    }
}

/// Refuse a zip whose entries say they unpack past [`MAX_UNPACKED_BYTES`]
/// (the zip reader holds each entry to the size it declares).
fn zip_within_cap(archive: &Path) -> Result<(), String> {
    let file = std::fs::File::open(archive)
        .map_err(|e| format!("cannot open {}: {e}", archive.display()))?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))
        .map_err(|_| "the download is not a valid zip".to_string())?;
    let total = (0..zip.len())
        .filter_map(|i| zip.by_index_raw(i).ok().map(|entry| entry.size()))
        .fold(0u64, u64::saturating_add);
    if total > MAX_UNPACKED_BYTES {
        return Err(format!(
            "the archive unpacks to more than {} GiB",
            MAX_UNPACKED_BYTES >> 30
        ));
    }
    Ok(())
}

/// Every link in `root` points inside it, judged from where the link really
/// is (a link inside a linked folder, or a tree re-rooted on its one top
/// folder, cannot reach outside). Folders reached through a link are not
/// walked: they are inside `root` already.
pub fn check_links(root: &Path) -> Result<(), String> {
    let base = root
        .canonicalize()
        .map_err(|e| format!("cannot read {}: {e}", root.display()))?;
    let mut folders = vec![base.clone()];
    while let Some(folder) = folders.pop() {
        let entries = std::fs::read_dir(&folder)
            .map_err(|e| format!("cannot read {}: {e}", folder.display()))?;
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_symlink() {
                let target = std::fs::read_link(&path)
                    .map_err(|e| format!("cannot read link {}: {e}", path.display()))?;
                // Lexically from where it is, then where it really leads,
                // through every other link: both inside, and it leads somewhere.
                let leads = path.canonicalize();
                let inside = resolves_inside(&folder, &target, &base)
                    && leads.as_ref().is_ok_and(|real| real.starts_with(&base));
                if !inside {
                    return Err(format!(
                        "refusing a link that leaves the build or leads nowhere: {} -> {}",
                        path.strip_prefix(&base).unwrap_or(&path).display(),
                        target.display()
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Unpack a `.tar.gz`, keeping modes, refusing anything that would land
/// outside `dest` and links that point outside it, and stopping past
/// [`MAX_UNPACKED_BYTES`].
pub fn unpack_tar_gz(archive: &Path, dest: &Path) -> Result<(), String> {
    let file = std::fs::File::open(archive)
        .map_err(|e| format!("cannot open {}: {e}", archive.display()))?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(std::io::BufReader::new(file)));
    tar.set_preserve_permissions(true);
    tar.set_unpack_xattrs(false);
    tar.set_overwrite(false);
    std::fs::create_dir_all(dest).map_err(|e| format!("cannot create {}: {e}", dest.display()))?;
    let mut total = 0u64;
    let entries = tar
        .entries()
        .map_err(|_| "the download is not a valid .tar.gz".to_string())?;
    for entry in entries {
        let mut entry = entry.map_err(|_| "the download is not a valid .tar.gz".to_string())?;
        let kind = entry.header().entry_type();
        let rel = entry
            .path()
            .map_err(|_| "an archive path is not readable".to_string())?
            .into_owned();
        if !matches!(
            kind,
            tar::EntryType::Regular | tar::EntryType::Directory | tar::EntryType::Symlink
        ) {
            if kind.is_pax_global_extensions()
                || kind.is_pax_local_extensions()
                || kind.is_gnu_longname()
                || kind.is_gnu_longlink()
            {
                continue;
            }
            return Err(format!(
                "refusing an archive entry that is not a file, folder or link: {}",
                rel.display()
            ));
        }
        if kind == tar::EntryType::Symlink {
            let target = entry
                .link_name()
                .map_err(|_| "an archive link is not readable".to_string())?
                .ok_or_else(|| format!("an archive link has no target: {}", rel.display()))?
                .into_owned();
            if link_escapes(&rel, &target) {
                return Err(format!(
                    "refusing a link that leaves the archive: {} -> {}",
                    rel.display(),
                    target.display()
                ));
            }
        }
        // What it really writes: a PAX header can give a size the plain
        // header does not.
        total = total.saturating_add(entry.size());
        if total > MAX_UNPACKED_BYTES {
            return Err(format!(
                "the archive unpacks to more than {} GiB",
                MAX_UNPACKED_BYTES >> 30
            ));
        }
        let landed = entry
            .unpack_in(dest)
            .map_err(|e| format!("cannot unpack {}: {e}", rel.display()))?;
        if !landed {
            return Err(format!(
                "refusing an archive path outside its folder: {}",
                rel.display()
            ));
        }
    }
    Ok(())
}

/// The archive's root: the staging folder, or the one folder it holds when
/// it holds nothing else (a macOS `.app` bundle is never taken as the root).
/// The `._` AppleDouble files a macOS `tar` adds beside each entry do not
/// count.
pub fn single_root(staging: &Path) -> Result<PathBuf, String> {
    let entries: Vec<_> = std::fs::read_dir(staging)
        .map_err(|e| format!("cannot read {}: {e}", staging.display()))?
        .filter_map(Result::ok)
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with("._"))
        .collect();
    if let [only] = entries.as_slice() {
        let path = only.path();
        let is_app = path.extension().is_some_and(|ext| ext == "app");
        if !is_app && only.file_type().is_ok_and(|t| t.is_dir()) {
            return Ok(path);
        }
    }
    Ok(staging.to_path_buf())
}

/// Remove `dir`'s builds other than `current`, `previous` and any a process
/// of this user still executes. Linux only: elsewhere the worker cannot tell
/// which builds are running, so it removes none.
fn prune(dir: &Path) {
    if !cfg!(target_os = "linux") {
        return;
    }
    let keep: Vec<String> = [read_name(dir, CURRENT), read_name(dir, PREVIOUS)]
        .into_iter()
        .flatten()
        .collect();
    let running = running_builds(Path::new("/proc"), dir);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_build = entry.file_type().is_ok_and(|t| t.is_dir()) && !name.starts_with('.');
        if !is_build || keep.contains(&name) {
            continue;
        }
        if running.contains(&name) {
            tracing::info!(build = %name, "kept a provided chromium a process still runs");
            continue;
        }
        if std::fs::remove_dir_all(entry.path()).is_ok() {
            tracing::info!(build = %name, "removed an old provided chromium");
        }
    }
}

/// The builds under `dir` whose files the processes in `proc` execute.
pub fn running_builds(proc: &Path, dir: &Path) -> Vec<String> {
    let Ok(dir) = dir.canonicalize() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(proc) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let is_pid = entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()));
        if !is_pid {
            continue;
        }
        let Ok(exe) = std::fs::read_link(entry.path().join("exe")) else {
            continue;
        };
        let exe = PathBuf::from(
            exe.to_string_lossy()
                .trim_end_matches(" (deleted)")
                .to_string(),
        );
        if let Ok(rest) = exe.strip_prefix(&dir)
            && let Some(std::path::Component::Normal(build)) = rest.components().next()
        {
            let build = build.to_string_lossy().into_owned();
            if !found.contains(&build) {
                found.push(build);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tar_gz(files: &[(&str, &[u8], u32)], links: &[(&str, &str)]) -> Vec<u8> {
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        for (path, body, mode) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(*mode);
            header.set_entry_type(tar::EntryType::Regular);
            header.set_cksum();
            builder.append_data(&mut header, path, *body).unwrap();
        }
        for (path, target) in links {
            let mut header = tar::Header::new_gnu();
            header.set_size(0);
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_mode(0o777);
            builder.append_link(&mut header, path, target).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "browser-provided-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_tar_gz_unpacks_with_modes_and_one_top_folder_is_its_root() {
        let dir = temp("unpack");
        let archive = dir.join("a.tar.gz");
        std::fs::write(
            &archive,
            tar_gz(
                &[
                    ("vendor-146/chrome", b"#!/bin/sh\n", 0o755),
                    ("vendor-146/lib.so", b"x", 0o644),
                ],
                &[("vendor-146/chrome-link", "chrome")],
            ),
        )
        .unwrap();
        let staging = dir.join("staging");
        unpack_tar_gz(&archive, &staging).unwrap();
        let root = single_root(&staging).unwrap();
        assert_eq!(root, staging.join("vendor-146"));
        assert!(is_executable(&root.join("chrome")));
        assert!(!is_executable(&root.join("lib.so")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_tar_gz_cannot_write_or_link_outside() {
        let dir = temp("escape");
        let archive = dir.join("a.tar.gz");
        std::fs::write(&archive, tar_gz(&[], &[("evil", "../../outside")])).unwrap();
        let err = unpack_tar_gz(&archive, &dir.join("s1")).unwrap_err();
        assert!(err.contains("leaves the archive"), "{err}");
        std::fs::write(&archive, tar_gz(&[], &[("evil", "/etc/passwd")])).unwrap();
        assert!(unpack_tar_gz(&archive, &dir.join("s2")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn links_are_checked_from_where_they_really_are() {
        let dir = temp("links");
        let root = dir.join("build");
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::os::unix::fs::symlink("../b", root.join("a/b/ok")).unwrap();
        assert!(check_links(&root).is_ok());
        // Inside the staging folder, outside the build once re-rooted.
        std::os::unix::fs::symlink("../../other", root.join("a/out")).unwrap();
        assert!(check_links(&root).unwrap_err().contains("leaves the build"));
        std::fs::remove_file(root.join("a/out")).unwrap();
        // A link made through another link is judged where it really is:
        // `a/up/a/far` is `a/far`, from where `../..` leaves the build.
        std::os::unix::fs::symlink("..", root.join("a/up")).unwrap();
        assert!(check_links(&root).is_ok());
        std::os::unix::fs::symlink("../..", root.join("a/up/a/far")).unwrap();
        assert!(check_links(&root).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn links_are_judged_from_their_own_folder() {
        assert!(!link_escapes(Path::new("a/b/link"), Path::new("../c")));
        assert!(link_escapes(Path::new("a/link"), Path::new("../../c")));
        assert!(link_escapes(Path::new("link"), Path::new("../c")));
        assert!(link_escapes(Path::new("a/link"), Path::new("/abs")));
        // A leading `./` is no level of its own.
        assert!(link_escapes(Path::new("./a/l"), Path::new("../../x")));
    }

    #[test]
    fn several_top_entries_or_an_app_keep_the_staging_root() {
        let dir = temp("roots");
        std::fs::create_dir_all(dir.join("a/x")).unwrap();
        std::fs::write(dir.join("a/x/chrome"), b"").unwrap();
        std::fs::write(dir.join("a/readme"), b"").unwrap();
        assert_eq!(single_root(&dir.join("a")).unwrap(), dir.join("a"));
        std::fs::create_dir_all(dir.join("b/Vendor.app/Contents")).unwrap();
        assert_eq!(single_root(&dir.join("b")).unwrap(), dir.join("b"));
        // A macOS tar's AppleDouble file beside the one folder does not count.
        std::fs::create_dir_all(dir.join("c/vendor-1")).unwrap();
        std::fs::write(dir.join("c/._vendor-1"), b"").unwrap();
        assert_eq!(single_root(&dir.join("c")).unwrap(), dir.join("c/vendor-1"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn current_and_previous_follow_the_launched_builds() {
        let dir = temp("names");
        mark_current(&dir, "one").unwrap();
        assert_eq!(read_name(&dir, CURRENT).as_deref(), Some("one"));
        assert_eq!(read_name(&dir, PREVIOUS), None);
        mark_current(&dir, "two").unwrap();
        mark_current(&dir, "two").unwrap();
        assert_eq!(read_name(&dir, CURRENT).as_deref(), Some("two"));
        assert_eq!(read_name(&dir, PREVIOUS).as_deref(), Some("one"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn running_builds_reads_exe_links_under_the_folder() {
        let dir = temp("proc");
        let builds = dir.join("builds");
        std::fs::create_dir_all(builds.join("old")).unwrap();
        std::fs::write(builds.join("old/chrome"), b"").unwrap();
        let proc = dir.join("proc");
        std::fs::create_dir_all(proc.join("123")).unwrap();
        std::fs::create_dir_all(proc.join("self")).unwrap();
        std::os::unix::fs::symlink(
            builds.canonicalize().unwrap().join("old/chrome"),
            proc.join("123/exe"),
        )
        .unwrap();
        std::os::unix::fs::symlink("/bin/sh", proc.join("self/exe")).unwrap();
        assert_eq!(running_builds(&proc, &builds), vec!["old".to_string()]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_installed_build_must_match_its_marker() {
        let dir = temp("marker");
        let dest = dir.join("vendor-1");
        std::fs::create_dir_all(&dest).unwrap();
        let exe = dest.join("chrome");
        std::fs::write(&exe, b"#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let build = Build {
            id: "vendor-1".into(),
            url: url::Url::parse("https://downloads.example.com/1").unwrap(),
            headers: Vec::new(),
            sha256: "b".repeat(64),
            format: ArchiveFormat::TarGz,
            executable: "chrome".into(),
        };
        assert_eq!(installed(&dest, &build), None);
        let marker = Marker {
            id: build.id.clone(),
            sha256: build.sha256.clone(),
            executable: "chrome".into(),
            installed_at: 0,
        };
        std::fs::write(dest.join(MARKER), serde_json::to_vec(&marker).unwrap()).unwrap();
        assert_eq!(installed(&dest, &build), Some(exe));
        let other = Build {
            sha256: "c".repeat(64),
            ..build
        };
        assert_eq!(installed(&dest, &other), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A one-file HTTP server on loopback: answers every GET with `body`,
    /// and records each request's headers.
    async fn serve(body: Vec<u8>) -> (String, std::sync::Arc<Mutex<Vec<String>>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/build.tar.gz", listener.local_addr().unwrap());
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    let Ok(n) = socket.read(&mut buf).await else {
                        break;
                    };
                    if n == 0 {
                        break;
                    }
                    request.extend_from_slice(&buf[..n]);
                }
                log.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&request).into_owned());
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(&body).await;
            }
        });
        (url, seen)
    }

    fn build_at(url: &str, archive: &[u8]) -> Build {
        Build {
            id: "vendor-2".into(),
            url: url::Url::parse(url).unwrap(),
            headers: vec![(
                "X-Licence".into(),
                super::super::provider::Hidden::for_tests("key-abc"),
            )],
            sha256: hex(&Sha256::digest(archive)),
            format: ArchiveFormat::TarGz,
            executable: "chrome".into(),
        }
    }

    #[tokio::test]
    async fn a_build_downloads_once_with_its_headers_and_is_reused() {
        let root = temp("ensure");
        let archive = tar_gz(&[("vendor-2/chrome", b"#!/bin/sh\n", 0o755)], &[]);
        let (url, seen) = serve(archive.clone()).await;
        let build = build_at(&url, &archive);
        let exe = ensure(root.clone(), "vendor".into(), build.clone())
            .await
            .unwrap();
        assert_eq!(exe, root.join("vendor/vendor-2/chrome"));
        assert!(is_executable(&exe));
        assert_eq!(
            read_name(&root.join("vendor"), CURRENT).as_deref(),
            Some("vendor-2")
        );
        let again = ensure(root.clone(), "vendor".into(), build).await.unwrap();
        assert_eq!(again, exe);
        let requests = seen.lock().unwrap().clone();
        assert_eq!(requests.len(), 1, "downloaded again");
        assert!(
            requests[0]
                .to_ascii_lowercase()
                .contains("x-licence: key-abc"),
            "{}",
            requests[0]
        );
        // Nothing of the download is left beside the build.
        let leftovers: Vec<_> = std::fs::read_dir(root.join("vendor"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains("partial") || n.contains("staging"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn a_build_whose_hash_differs_is_not_kept() {
        let root = temp("mismatch");
        let archive = tar_gz(&[("chrome", b"#!/bin/sh\n", 0o755)], &[]);
        let (url, _) = serve(archive.clone()).await;
        let build = Build {
            sha256: "0".repeat(64),
            ..build_at(&url, &archive)
        };
        let error = ensure(root.clone(), "vendor".into(), build)
            .await
            .unwrap_err();
        assert!(error.contains("nothing was kept"), "{error}");
        assert!(!error.contains("key-abc"), "{error}");
        assert!(!root.join("vendor/vendor-2").exists());
        assert_eq!(read_name(&root.join("vendor"), CURRENT), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn a_build_without_its_executable_is_not_kept() {
        let root = temp("noexe");
        let archive = tar_gz(&[("vendor-2/readme", b"x", 0o644)], &[]);
        let (url, _) = serve(archive.clone()).await;
        let error = ensure(root.clone(), "vendor".into(), build_at(&url, &archive))
            .await
            .unwrap_err();
        assert!(error.contains("no executable"), "{error}");
        assert!(!root.join("vendor/vendor-2").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A loopback server that answers every GET with a redirect to `to`,
    /// recording each request's head.
    async fn redirect_to(to: String) -> (String, std::sync::Arc<Mutex<Vec<String>>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/build.tar.gz", listener.local_addr().unwrap());
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                log.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase());
                let head = format!(
                    "HTTP/1.1 302 Found\r\nlocation: {to}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                );
                let _ = socket.write_all(head.as_bytes()).await;
            }
        });
        (url, seen)
    }

    #[tokio::test]
    async fn headers_go_only_to_the_builds_own_origin() {
        let root = temp("redirect");
        let archive = tar_gz(&[("vendor-2/chrome", b"#!/bin/sh\n", 0o755)], &[]);
        let (storage, at_storage) = serve(archive.clone()).await;
        // Another origin: the same loopback, named differently.
        let storage = storage.replace("127.0.0.1", "localhost");
        let (front, at_front) = redirect_to(storage).await;
        let exe = ensure(root.clone(), "vendor".into(), build_at(&front, &archive))
            .await
            .unwrap();
        assert!(is_executable(&exe));
        let front_seen = at_front.lock().unwrap().clone();
        let storage_seen = at_storage.lock().unwrap().clone();
        assert!(
            front_seen[0].contains("x-licence: key-abc"),
            "{front_seen:?}"
        );
        assert_eq!(storage_seen.len(), 1);
        assert!(!storage_seen[0].contains("key-abc"), "{storage_seen:?}");
        assert!(!storage_seen[0].contains("referer"), "{storage_seen:?}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn redirects_never_leave_https_or_reach_plain_http_elsewhere() {
        let url = |s: &str| url::Url::parse(s).unwrap();
        assert_eq!(
            redirect_refused(&url("https://a.example/x"), &url("https://b.example/y")),
            None
        );
        assert!(
            redirect_refused(&url("https://a.example/x"), &url("http://a.example/y")).is_some()
        );
        assert!(
            redirect_refused(&url("http://127.0.0.1:1/x"), &url("http://b.example/y")).is_some()
        );
        assert_eq!(
            redirect_refused(&url("http://127.0.0.1:1/x"), &url("http://localhost:2/y")),
            None
        );
        assert!(
            redirect_refused(&url("https://a.example/x"), &url("file:///etc/passwd")).is_some()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_zip_cannot_write_through_a_link_it_made() {
        use std::io::Write;
        let dir = temp("zipchain");
        let path = dir.join("a.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        // `a/up` is the archive's root; `a/up/a/up2` is then `a/up2`, two
        // levels above which is outside; `a/up2/x` would land there.
        zip.add_symlink("a/up", "..", opts).unwrap();
        zip.add_symlink("a/up/a/up2", "../..", opts).unwrap();
        zip.start_file("a/up2/x", opts).unwrap();
        zip.write_all(b"escaped").unwrap();
        zip.finish().unwrap();
        let dest = dir.join("staging");
        let result = extract_zip(&path, &dest, |_, _| {});
        assert!(result.is_err(), "{result:?}");
        assert!(!dir.join("x").exists());
        // Nor an empty folder made through such a chain (`a/far` is the
        // staging folder's parent, where `made-outside` would land).
        let path = dir.join("b.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        zip.add_symlink("a/up", "..", opts).unwrap();
        zip.add_symlink("a/up/a/up/a/far", "../..", opts).unwrap();
        zip.add_directory("a/far/made-outside", opts).unwrap();
        zip.finish().unwrap();
        let dest = dir.join("staging-b");
        assert!(extract_zip(&path, &dest, |_, _| {}).is_err());
        assert!(!dir.join("made-outside").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A loopback server whose first answer is `first` (raw HTTP, `{base}`
    /// its own address), its later answers `then`.
    async fn scripted(
        first: String,
        then: Vec<u8>,
    ) -> (String, std::sync::Arc<Mutex<Vec<String>>>) {
        scripted_with(first, Some(then)).await
    }

    /// [`scripted`]; with no `then`, every answer is `first`.
    async fn scripted_with(
        first: String,
        then: Option<Vec<u8>>,
    ) -> (String, std::sync::Arc<Mutex<Vec<String>>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let first = first.replace("{base}", &base);
        tokio::spawn(async move {
            let mut answered = 0usize;
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                log.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase());
                if answered == 0 || then.is_none() {
                    let _ = socket.write_all(first.as_bytes()).await;
                } else if let Some(then) = &then {
                    let head = format!(
                        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        then.len()
                    );
                    let _ = socket.write_all(head.as_bytes()).await;
                    let _ = socket.write_all(then).await;
                }
                answered += 1;
            }
        });
        (format!("{base}/build.tar.gz"), seen)
    }

    #[tokio::test]
    async fn a_redirect_on_the_same_origin_keeps_the_headers_and_a_relative_location_works() {
        let root = temp("same-origin");
        let archive = tar_gz(&[("vendor-2/chrome", b"#!/bin/sh\n", 0o755)], &[]);
        let (url, seen) = scripted(
            "HTTP/1.1 302 Found\r\nlocation: /real.tar.gz\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".into(),
            archive.clone(),
        )
        .await;
        ensure(root.clone(), "vendor".into(), build_at(&url, &archive))
            .await
            .unwrap();
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert!(seen[1].starts_with("get /real.tar.gz"), "{seen:?}");
        assert!(seen[1].contains("x-licence: key-abc"), "{seen:?}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn a_redirect_nowhere_or_in_a_loop_keeps_nothing() {
        let root = temp("bad-redirects");
        let archive = tar_gz(&[("vendor-2/chrome", b"#!/bin/sh\n", 0o755)], &[]);
        let (nowhere, _) = scripted(
            "HTTP/1.1 302 Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".into(),
            archive.clone(),
        )
        .await;
        let error = ensure(root.clone(), "vendor".into(), build_at(&nowhere, &archive))
            .await
            .unwrap_err();
        assert!(error.contains("redirected nowhere"), "{error}");
        let (looping, seen) = scripted_with(
            "HTTP/1.1 302 Found\r\nlocation: {base}/build.tar.gz\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".into(),
            None,
        )
        .await;
        let looped = Build {
            id: "loop-1".into(),
            ..build_at(&looping, &archive)
        };
        let error = ensure(root.clone(), "vendor".into(), looped)
            .await
            .unwrap_err();
        assert!(error.contains("more than 10 times"), "{error}");
        assert_eq!(seen.lock().unwrap().len(), 11);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn a_stalled_download_gives_up_on_its_chunk_timeout() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let root = temp("stall");
        // Headers and three bytes of a thousand, then nothing, the connection
        // kept open.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/build.tar.gz", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let _ = socket.read(&mut buf).await;
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 1000\r\n\r\nabc")
                .await;
            tokio::time::sleep(Duration::from_secs(30)).await;
            drop(socket);
        });
        let archive = tar_gz(&[("chrome", b"x", 0o755)], &[]);
        let timings = Timings {
            chunk: Duration::from_millis(200),
            ..Timings::default()
        };
        let started = std::time::Instant::now();
        let error = ensure_with(
            root.clone(),
            "vendor".into(),
            Build {
                id: "stall-1".into(),
                ..build_at(&url, &archive)
            },
            timings,
        )
        .await
        .unwrap_err();
        assert!(error.contains("stalled"), "{error}");
        assert!(started.elapsed() >= Duration::from_millis(200));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn a_failed_install_is_not_downloaded_again_at_once() {
        let root = temp("failed-once");
        let archive = tar_gz(&[("chrome", b"#!/bin/sh\n", 0o755)], &[]);
        let (url, seen) = serve(archive.clone()).await;
        let build = Build {
            id: "fail-1".into(),
            sha256: "1".repeat(64),
            ..build_at(&url, &archive)
        };
        let first = ensure(root.clone(), "vendor".into(), build.clone())
            .await
            .unwrap_err();
        let second = ensure(root.clone(), "vendor".into(), build)
            .await
            .unwrap_err();
        assert!(first.contains("nothing was kept"), "{first}");
        assert!(second.contains("not tried again"), "{second}");
        assert_eq!(seen.lock().unwrap().len(), 1);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_through_another_link_cannot_leave_the_build() {
        let dir = temp("deep-links");
        let root = dir.join("build");
        let deep = root.join("d0/d1/d2");
        std::fs::create_dir_all(&deep).unwrap();
        // `d0/d1/d2/u` leads back to the build's root; `L` then climbs out
        // through it, though each looks inside on its own.
        std::os::unix::fs::symlink("../../..", deep.join("u")).unwrap();
        std::os::unix::fs::symlink("d0/d1/d2/u/../outside", root.join("L")).unwrap();
        std::fs::write(dir.join("outside"), b"").unwrap();
        let error = check_links(&root).unwrap_err();
        assert!(error.contains("leaves the build"), "{error}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn callers_naming_other_executables_never_share_an_answer() {
        let root = temp("two-executables");
        let archive = tar_gz(
            &[
                ("vendor-2/chrome", b"#!/bin/sh\n", 0o755),
                ("vendor-2/headless-shell", b"#!/bin/sh\n", 0o755),
            ],
            &[],
        );
        let (url, _seen) = serve(archive.clone()).await;
        let headful = build_at(&url, &archive);
        let headless = Build {
            executable: "headless-shell".into(),
            ..headful.clone()
        };
        // The second asks while the first is still installing.
        let (first, second) = tokio::join!(
            ensure(root.clone(), "vendor".into(), headful),
            ensure(root.clone(), "vendor".into(), headless),
        );
        assert!(first.unwrap().ends_with("chrome"));
        // On Linux it installs again for its own executable; elsewhere the
        // folder is refused. Never the other caller's executable.
        match second {
            Ok(exe) => assert!(exe.ends_with("headless-shell"), "{}", exe.display()),
            Err(why) if !cfg!(target_os = "linux") => {
                assert!(why.contains("does not hold the build"), "{why}");
            }
            Err(why) => panic!("{why}"),
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn a_remembered_failure_does_not_hide_a_build_on_disk() {
        let root = temp("failed-then-there");
        let archive = tar_gz(&[("vendor-2/chrome", b"#!/bin/sh\n", 0o755)], &[]);
        let (url, seen) = serve(archive.clone()).await;
        let good = build_at(&url, &archive);
        // Another worker sharing the cache installed it after this one failed.
        FAILED.lock().unwrap().insert(
            (
                dir_for(&root, "vendor").join(&good.id),
                good.sha256.clone(),
                good.executable.clone(),
            ),
            (std::time::Instant::now(), "an earlier failure".into()),
        );
        let dest = dir_for(&root, "vendor").join(&good.id);
        std::fs::create_dir_all(&dest).unwrap();
        let exe = dest.join("chrome");
        std::fs::write(&exe, b"#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let marker = Marker {
            id: good.id.clone(),
            sha256: good.sha256.clone(),
            executable: "chrome".into(),
            installed_at: 0,
        };
        std::fs::write(dest.join(MARKER), serde_json::to_vec(&marker).unwrap()).unwrap();
        assert_eq!(
            ensure(root.clone(), "vendor".into(), good).await.unwrap(),
            exe
        );
        assert!(seen.lock().unwrap().is_empty(), "downloaded again");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
