//! Download sources: workers registry (HTTP) and GitHub repo (git clone).
//!
//! Each source produces a [`DownloadResult`] describing what landed on
//! disk. The high-level `skills::download` function in
//! [`crate::functions::download`] picks one of these based on the
//! incoming arguments and calls `skills::on-change` /
//! `system-prompts::on-change` / `agents::on-change` afterwards.

pub mod git;
pub mod registry;

use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// User-agent string sent on every outbound HTTP request from this
/// worker. Mirrors the `iii-directory/<version>` convention so the
/// registry can correlate traffic to a specific worker release.
pub const HTTP_USER_AGENT: &str = concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION"));

/// Shared `reqwest::Client` builder used by every HTTP caller in this
/// crate (`sources::registry::download`, `functions::registry::*`).
/// Centralises TLS settings, timeout, and the `User-Agent` header so
/// every outbound call looks the same on the wire.
pub fn build_http_client(timeout_ms: u64) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_millis(timeout_ms))
        .user_agent(HTTP_USER_AGENT)
        .build()
        .map_err(|e| format!("build http client: {e}"))
}

/// An agent profile a registry download did not write because the file on
/// disk is not this worker's untouched copy.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
pub struct SkippedAgent {
    pub id: String,
    /// The owning kit (`<handle>/<name>`), `worker <name>` for a profile
    /// another worker wrote, or `project` for one made or edited here.
    pub owned_by: String,
}

/// Outcome of a single `skills::download` invocation. The high-level
/// function turns this into a JSON response and uses the counts to
/// decide which `on-change` functions to call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadResult {
    pub namespace: String,
    pub skills_written: Vec<String>,
    pub system_prompts_written: Vec<String>,
    pub agents_written: Vec<String>,
    /// Registry agent entries left alone: a kit, another worker or the
    /// project owns the file on disk.
    pub agents_skipped: Vec<SkippedAgent>,
    /// sha256 of every agent profile written, by id — recorded in the
    /// worker's completion marker so profile origins can be told apart.
    pub agent_shas: BTreeMap<String, String>,
    /// sha256 of every other file of the bundle, by namespace-relative path —
    /// recorded in the marker so the next download can tell an edited file.
    pub file_shas: BTreeMap<String, String>,
    /// Version the registry answered with, when it said.
    pub version: Option<String>,
}

impl DownloadResult {
    pub fn new(namespace: impl Into<String>) -> Self {
        Self {
            namespace: namespace.into(),
            skills_written: Vec::new(),
            system_prompts_written: Vec::new(),
            agents_written: Vec::new(),
            agents_skipped: Vec::new(),
            agent_shas: BTreeMap::new(),
            file_shas: BTreeMap::new(),
            version: None,
        }
    }

    pub fn total_files(&self) -> usize {
        self.skills_written.len() + self.system_prompts_written.len() + self.agents_written.len()
    }
}

/// Reject any path that:
///
/// - is absolute,
/// - contains `..` components, or
/// - contains a `prefix:` (Windows drive) component.
///
/// Returns the cleaned `PathBuf` (still relative) on success. Used by
/// every download source before it joins the path under
/// `<skills_folder>/<namespace>/`.
pub fn validate_relative_path(raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty() {
        return Err("path must be non-empty".into());
    }
    let candidate = Path::new(raw);
    if candidate.is_absolute() {
        return Err(format!("path may not be absolute: {raw:?}"));
    }
    let mut out = PathBuf::new();
    for component in candidate.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(format!("path may not contain '..': {raw:?}"));
            }
            Component::Prefix(_) | Component::RootDir => {
                return Err(format!("path may not contain a prefix or root: {raw:?}"));
            }
        }
    }
    if out.as_os_str().is_empty() {
        return Err(format!("path resolved to empty: {raw:?}"));
    }
    Ok(out)
}

/// A file's current bytes, `None` when there is no such file. Any other
/// failure is an error: a file that cannot be read must not be replaced.
pub fn read_existing(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("read {}: {e}", path.display())),
    }
}

/// Copy `contents`, the current bytes of `path`, to `<file>.<sha>.bak` next
/// to it. Named by content, so one backup never replaces another.
pub fn back_up(path: &Path, contents: &[u8]) -> Result<PathBuf, String> {
    let sha = crate::kits::lock::sha256_hex(contents);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.bak", &sha[..8]));
    let backup = path.with_file_name(name);
    std::fs::write(&backup, contents).map_err(|e| format!("write {}: {e}", backup.display()))?;
    Ok(backup)
}

/// The longest part of a file's name [`staging_name`] keeps, in bytes.
const STAGING_FILE_BYTES: usize = 64;

/// The name a write of `file_name` stages under: `.<file>.<pid>.<uuid>.tmp`.
/// Hidden, unique (two writers never share one) and never ending in `.md`,
/// so no scanner (nor Claude Code) takes a leftover for content. `<file>`
/// is cut to its first [`STAGING_FILE_BYTES`] bytes, so a file whose name is
/// near the file system's 255-byte limit can still be staged.
pub fn staging_name(file_name: &str) -> String {
    let mut end = file_name.len().min(STAGING_FILE_BYTES);
    while !file_name.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        ".{}.{}.{}.tmp",
        &file_name[..end],
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    )
}

/// Is `name` one of [`staging_name`]'s, e.g. left behind by a crash?
pub fn is_staging_name(name: &str) -> bool {
    let Some(stem) = name.strip_prefix('.').and_then(|n| n.strip_suffix(".tmp")) else {
        return false;
    };
    let mut parts = stem.rsplitn(3, '.');
    let (Some(uuid), Some(pid), Some(file)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !file.is_empty()
        && uuid.len() == 32
        && uuid.bytes().all(|b| b.is_ascii_hexdigit())
        && !pid.is_empty()
        && pid.bytes().all(|b| b.is_ascii_digit())
}

/// Held by whatever in this worker reads a profile of the agents folder, or
/// a kit's file, decides, and writes or deletes it: what it read is then
/// still there when it does. (An editor outside this worker takes no part.)
static AGENT_WRITES: Mutex<()> = Mutex::new(());

pub(crate) fn lock_agent_writes() -> MutexGuard<'static, ()> {
    AGENT_WRITES.lock().unwrap_or_else(|p| p.into_inner())
}

/// Atomically write `contents` to `dest` through a temporary file named by
/// [`staging_name`] (created exclusively) and a rename. Creates the parent
/// directory if missing.
pub fn write_file_atomic(dest: &Path, contents: &[u8]) -> Result<(), String> {
    let tmp = stage(dest, contents)?;
    // Mark BEFORE the rename, not after: the kernel queues `IN_MOVED_TO`
    // inside `rename(2)`, so the watcher thread can observe the event
    // before this one resumes — marking afterwards races, and losing that
    // race both fires a spurious `external` and leaves an unconsumed mark
    // that swallows the next genuine edit. A rename that then fails leaves
    // a stale mark for at most `SELF_WRITE_TTL`, and already returns Err.
    mark_self_write(dest);
    std::fs::rename(&tmp, dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("rename {} -> {}: {e}", tmp.display(), dest.display())
    })?;
    Ok(())
}

/// [`write_file_atomic`] for a file that must not exist yet. `Ok(false)`:
/// something is at `dest` now, and it was left as it is.
pub fn create_file_atomic(dest: &Path, contents: &[u8]) -> Result<bool, String> {
    let tmp = stage(dest, contents)?;
    mark_self_write(dest);
    let created = crate::kits::claude::publish(&tmp, dest);
    if !matches!(created, Ok(true)) {
        take_self_write(dest);
    }
    created
}

/// Write `contents` to a new temporary file next to `dest`, creating the
/// folder if missing.
fn stage(dest: &Path, contents: &[u8]) -> Result<PathBuf, String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create_dir_all {}: {e}", parent.display()))?;
    }
    let tmp = dest.with_file_name(staging_name(
        &dest.file_name().unwrap_or_default().to_string_lossy(),
    ));
    let write = || -> std::io::Result<()> {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(contents)
    };
    if let Err(e) = write() {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("write {}: {e}", tmp.display()));
    }
    Ok(tmp)
}

/// Paths this worker just wrote, so the fs watcher can tell its own
/// writes from external ones (worker-mediated writes already fan out a
/// precise on-change op; re-reporting them as `external` would notify
/// subscribers twice). TTL bounds the map when no watcher is draining
/// (tests, watch-init failure). Best-effort: >TTL watcher lag yields a
/// spurious extra refresh, never a lost one.
static SELF_WRITES: OnceLock<Mutex<HashMap<PathBuf, Instant>>> = OnceLock::new();
const SELF_WRITE_TTL: Duration = Duration::from_secs(5);

fn self_writes() -> &'static Mutex<HashMap<PathBuf, Instant>> {
    SELF_WRITES.get_or_init(Default::default)
}

/// `pub(crate)` so delete paths (which have no atomic write to piggyback
/// on) can suppress their own watcher event before `remove_file`.
pub(crate) fn mark_self_write(path: &Path) {
    let mut map = self_writes().lock().unwrap_or_else(|p| p.into_inner());
    let now = Instant::now();
    map.retain(|_, t| now.duration_since(*t) < SELF_WRITE_TTL);
    map.insert(path.to_path_buf(), now);
}

/// True (consuming the mark) when `path` was written by this worker
/// within the TTL — the fs watcher drops such events.
pub fn take_self_write(path: &Path) -> bool {
    let mut map = self_writes().lock().unwrap_or_else(|p| p.into_inner());
    let now = Instant::now();
    map.retain(|_, t| now.duration_since(*t) < SELF_WRITE_TTL);
    map.remove(path).is_some()
}

/// Test seam for the suppression set.
#[cfg(test)]
pub fn mark_self_write_for_tests(path: &Path) {
    mark_self_write(path);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_relative_path_rejects_absolute() {
        assert!(validate_relative_path("/etc/passwd").is_err());
    }

    #[test]
    fn validate_relative_path_rejects_parent_traversal() {
        assert!(validate_relative_path("../etc/passwd").is_err());
        assert!(validate_relative_path("a/../b").is_err());
    }

    #[test]
    fn validate_relative_path_rejects_empty() {
        assert!(validate_relative_path("").is_err());
        assert!(validate_relative_path(".").is_err());
        assert!(validate_relative_path("./").is_err());
    }

    #[test]
    fn validate_relative_path_accepts_simple_paths() {
        assert_eq!(
            validate_relative_path("foo.md").unwrap(),
            PathBuf::from("foo.md")
        );
        assert_eq!(
            validate_relative_path("a/b/c.md").unwrap(),
            PathBuf::from("a/b/c.md")
        );
    }

    #[test]
    fn validate_relative_path_strips_curdir_components() {
        // "./a/./b.md" → "a/b.md"
        assert_eq!(
            validate_relative_path("./a/./b.md").unwrap(),
            PathBuf::from("a/b.md")
        );
    }

    #[test]
    fn write_file_atomic_creates_parent_and_writes_contents() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("nested/dir/foo.md");
        write_file_atomic(&dest, b"hello").unwrap();
        let read = std::fs::read_to_string(&dest).unwrap();
        assert_eq!(read, "hello");
    }

    #[test]
    fn write_file_atomic_overwrites_existing() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("foo.md");
        std::fs::write(&dest, "old").unwrap();
        write_file_atomic(&dest, b"new").unwrap();
        let read = std::fs::read_to_string(&dest).unwrap();
        assert_eq!(read, "new");
    }

    #[test]
    fn write_file_atomic_stages_under_a_unique_name() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("SKILL.md");
        // A stale staging file from the old fixed name is never reused.
        std::fs::write(tmp.path().join("SKILL.md.tmp"), "stale").unwrap();
        write_file_atomic(&dest, b"one").unwrap();
        write_file_atomic(&dest, b"two").unwrap();
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "two");
        let mut names: Vec<String> = std::fs::read_dir(tmp.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, vec!["SKILL.md", "SKILL.md.tmp"]);
    }

    #[test]
    fn staging_names_are_recognised_and_never_markdown() {
        for file in ["SKILL.md", "upload.md", ".iii-kit.json", "kits.lock"] {
            let name = staging_name(file);
            assert!(name.starts_with('.') && name.ends_with(".tmp"), "{name}");
            assert!(!name.ends_with(".md"), "{name}");
            assert!(is_staging_name(&name), "{name}");
        }
        // A long name (bytes, multi-byte characters included) is cut, so the
        // staging name stays within the 255-byte limit of file systems.
        for file in [
            format!("{}.md", "a".repeat(250)),
            format!("{}.md", "é".repeat(125)),
        ] {
            assert!(file.len() <= 255);
            let name = staging_name(&file);
            assert!(name.len() <= 255, "{} bytes", name.len());
            assert!(name.starts_with(&format!(".{}", &file[..64])), "{name}");
            assert!(is_staging_name(&name), "{name}");
        }
        for other in [
            "SKILL.md",
            ".iii-kit.json",
            ".iii-kit.json.lock",
            "SKILL.md.tmp",
            ".SKILL.md.tmp",
            ".SKILL.md.12.notauuid.tmp",
            ".SKILL.md.x1.0123456789abcdef0123456789abcdef.tmp",
            "..1.0123456789abcdef0123456789abcdef.tmp",
        ] {
            assert!(!is_staging_name(other), "{other}");
        }
    }

    #[test]
    fn download_result_counts_total() {
        let mut r = DownloadResult::new("foo");
        r.skills_written.push("a.md".into());
        r.skills_written.push("b.md".into());
        assert_eq!(r.total_files(), 2);
    }
}
