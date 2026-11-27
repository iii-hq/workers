//! The Claude Code install target.
//!
//! A kit opts a skill into Claude Code by folder: every directory directly
//! under `skills/claude-code/` is one Claude Code skill (`SKILL.md` plus the
//! skill's other `.md` files). Those files install twice: as iii skills, like
//! every kit skill (`skills/<handle>/<kit>/claude-code/<name>/…`), and as a
//! native Claude Code skill under `claude_skills_folder` (default
//! `~/.claude/skills`), whose logical install paths are
//! `claude-skills/<name>/<rest>`.
//!
//! A Claude Code skills folder is shared by every project on the machine, so
//! each installed skill folder carries a small ownership marker,
//! `<claude_skills_folder>/<name>/.iii-kit.json`, listing the `kits.lock` of
//! every project that installed it through a kit. A removal then keeps files
//! another project still records, and a folder the kit does not own is a
//! plan decision rather than an overwrite.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::lock::KitsLock;
use super::plan::{Issue, KitsEnv};

/// Kit source folder whose sub-folders are Claude Code skills.
pub const SOURCE_PREFIX: &str = "skills/claude-code/";
/// Logical install-path prefix of the Claude Code copies.
pub const PATH_PREFIX: &str = "claude-skills/";
/// Ownership marker inside an installed Claude Code skill folder.
pub const MARKER_FILE: &str = ".iii-kit.json";
/// A skill's entry file.
pub const SKILL_FILE: &str = "SKILL.md";

const NAME_MAX_LEN: usize = 64;
/// How long an apply waits for a folder's marker lock (shorter in tests).
const MARKER_LOCK_WAIT: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_millis(300)
} else {
    std::time::Duration::from_secs(5)
};
/// How long a plan waits for an apply that is changing a marker.
const MARKER_READ_WAIT: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_millis(100)
} else {
    std::time::Duration::from_secs(1)
};
const DESCRIPTION_MAX_LEN: usize = 1024;

/// Where Claude Code skills go on this host, as listings and plans show it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClaudeTarget {
    /// `claude_skills_folder` is set.
    pub enabled: bool,
    /// Absolute folder, `null` when disabled.
    pub folder: Option<String>,
    /// `folder` with the home directory written as `~`.
    pub display: Option<String>,
    /// The folder, or its parent (`~/.claude`), exists: Claude Code has run here.
    pub detected: bool,
}

impl ClaudeTarget {
    pub fn of(env: &KitsEnv) -> Self {
        match &env.claude_skills_folder {
            None => Self::default(),
            Some(folder) => Self {
                enabled: true,
                folder: Some(folder.display().to_string()),
                display: Some(display_path(folder)),
                detected: folder.is_dir() || folder.parent().is_some_and(Path::is_dir),
            },
        }
    }

    /// The folder for messages: `~/.claude/skills`, never a home path.
    pub fn display_or_default(&self) -> &str {
        self.display
            .as_deref()
            .unwrap_or("the Claude Code skills folder")
    }
}

/// `path` with the home directory written as `~`.
pub fn display_path(path: &Path) -> String {
    if let Some(home) = dirs::home_dir()
        && let Ok(rest) = path.strip_prefix(&home)
    {
        return if rest.as_os_str().is_empty() {
            "~".to_string()
        } else {
            format!("~/{}", rest.display())
        };
    }
    path.display().to_string()
}

/// Agent-skills naming rules: lowercase letters, digits and single hyphens,
/// at most 64 characters, none of Anthropic's reserved words.
pub fn validate_skill_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > NAME_MAX_LEN {
        return Err(format!(
            "a Claude Code skill name has 1 to {NAME_MAX_LEN} characters: {name:?}"
        ));
    }
    let shape_ok = name.split('-').all(|part| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    });
    if !shape_ok {
        return Err(format!(
            "a Claude Code skill name is lowercase letters and digits joined by single hyphens: {name:?}"
        ));
    }
    if name.contains("anthropic") || name.contains("claude") {
        return Err(format!(
            "a Claude Code skill name may not contain \"anthropic\" or \"claude\": {name:?}"
        ));
    }
    Ok(())
}

/// `SKILL.md` must open with frontmatter whose `name` is the folder name and
/// whose `description` is a non-empty string of at most 1024 characters.
pub fn validate_skill_md(name: &str, content: &str) -> Result<(), String> {
    let (fm, _) = crate::fs_source::split_frontmatter(content);
    let Some(fm) = fm else {
        return Err("SKILL.md has no YAML frontmatter (---) block".into());
    };
    let value: serde_yaml_ng::Value = serde_yaml_ng::from_str(fm)
        .map_err(|e| format!("SKILL.md frontmatter is not valid YAML: {e}"))?;
    match value.get("name").and_then(|v| v.as_str()) {
        Some(n) if n == name => {}
        Some(n) => {
            return Err(format!(
                "SKILL.md frontmatter name {n:?} differs from its folder {name:?}"
            ));
        }
        None => return Err("SKILL.md frontmatter has no name".into()),
    }
    match value.get("description").and_then(|v| v.as_str()) {
        Some(d) if d.trim().is_empty() => Err("SKILL.md frontmatter description is empty".into()),
        Some(d) if d.chars().count() > DESCRIPTION_MAX_LEN => Err(format!(
            "SKILL.md frontmatter description is longer than {DESCRIPTION_MAX_LEN} characters"
        )),
        Some(_) => Ok(()),
        None => Err("SKILL.md frontmatter has no description".into()),
    }
}

/// `skills/claude-code/<name>/<rest>` → `(name, rest)`.
pub fn split_source(source: &str) -> Option<(&str, &str)> {
    let tail = source.strip_prefix(SOURCE_PREFIX)?;
    let (name, rest) = tail.split_once('/')?;
    (!name.is_empty() && !rest.is_empty()).then_some((name, rest))
}

/// `claude-skills/<name>/<rest>` → `(name, rest)`, only for a valid skill
/// name and a plain relative `rest` (no `.`, `..` or empty segments): an
/// install path read back from a hand-edited `kits.lock` can never name a
/// folder outside the Claude Code skills folder.
pub fn split_path(path: &str) -> Option<(&str, &str)> {
    let tail = path.strip_prefix(PATH_PREFIX)?;
    let (name, rest) = tail.split_once('/')?;
    let plain = rest
        .split('/')
        .all(|s| !s.is_empty() && s != "." && s != ".." && !s.contains('\\'));
    (validate_skill_name(name).is_ok() && plain).then_some((name, rest))
}

/// Is this a Claude Code install path?
pub fn is_claude_path(path: &str) -> bool {
    path.starts_with(PATH_PREFIX)
}

/// The skill folder name of a Claude Code install path.
pub fn skill_of(path: &str) -> Option<&str> {
    split_path(path).map(|(name, _)| name)
}

/// The Claude Code install path for a kit source, when the source sits in a
/// skill folder under `skills/claude-code/`.
pub fn path_for_source(source: &str) -> Option<String> {
    let (name, rest) = split_source(source)?;
    Some(format!("{PATH_PREFIX}{name}/{rest}"))
}

/// Inverse of [`path_for_source`].
pub fn source_for_path(path: &str) -> Option<String> {
    let (name, rest) = split_path(path)?;
    Some(format!("{SOURCE_PREFIX}{name}/{rest}"))
}

/// Id of a Claude Code file: the skill name for its `SKILL.md`, else
/// `<name>/<rest without .md>`.
pub fn id_for_path(path: &str) -> Option<String> {
    let (name, rest) = split_path(path)?;
    if rest == SKILL_FILE {
        return Some(name.to_string());
    }
    Some(format!(
        "{name}/{}",
        rest.strip_suffix(".md").unwrap_or(rest)
    ))
}

/// The Claude Code skill folders a kit version ships: valid folder names,
/// plus one `claude_skill_invalid` warning per folder (or stray file) that
/// cannot be installed for Claude Code. `files` are `(source, content)`.
pub fn skill_groups<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
    target: &ClaudeTarget,
) -> (BTreeSet<String>, Vec<Issue>) {
    let mut folders: BTreeMap<String, Option<&'a str>> = BTreeMap::new();
    let mut issues = Vec::new();
    for (source, content) in files {
        let Some(tail) = source.strip_prefix(SOURCE_PREFIX) else {
            continue;
        };
        match split_source(source) {
            Some((name, rest)) => {
                let entry = folders.entry(name.to_string()).or_default();
                if rest == SKILL_FILE {
                    *entry = Some(content);
                }
            }
            None => issues.push(Issue {
                code: "claude_skill_invalid".into(),
                path: Some(format!("{PATH_PREFIX}{tail}")),
                message: format!(
                    "{source} is not inside a skill folder, so it is not installed for Claude Code \
                     (it is still installed as an iii skill)."
                ),
            }),
        }
    }
    let mut valid = BTreeSet::new();
    for (name, skill_md) in folders {
        let check = validate_skill_name(&name).and_then(|()| match skill_md {
            Some(content) => validate_skill_md(&name, content),
            None => Err("the folder has no SKILL.md".into()),
        });
        match check {
            Ok(()) => {
                valid.insert(name);
            }
            Err(reason) => issues.push(Issue {
                code: "claude_skill_invalid".into(),
                path: Some(format!("{PATH_PREFIX}{name}/")),
                message: format!(
                    "{SOURCE_PREFIX}{name}/ is not a valid Claude Code skill ({reason}); it is not \
                     installed in {} (it is still installed as an iii skill).",
                    target.display_or_default()
                ),
            }),
        }
    }
    (valid, issues)
}

// ───────────────────────── safe disk access ─────────────────────────
//
// The Claude Code folder is the user's, shared by every project on the
// machine. Its root may itself be a link (tmux account folders link
// `skills` → `~/.claude/skills`), but nothing below it is ever followed:
// a linked skill folder or file is never read as ours, written, removed or
// given a marker. A file that exists but cannot be read is never "absent".

/// The first symbolic link (or non-folder) between `root` and `path`,
/// `path` included, as an error. `Ok` when every existing component below
/// the root is a real folder (and `path`, if it exists, a real file).
pub fn check_below_root(root: &Path, path: &Path) -> Result<(), String> {
    let rel = path
        .strip_prefix(root)
        .map_err(|_| format!("{} is outside {}", path.display(), root.display()))?;
    let mut current = root.to_path_buf();
    let parts: Vec<_> = rel.components().collect();
    if parts
        .iter()
        .any(|p| !matches!(p, std::path::Component::Normal(_)))
    {
        return Err(format!(
            "{} is not a plain path below {}",
            path.display(),
            display_path(root)
        ));
    }
    for (i, part) in parts.iter().enumerate() {
        current.push(part);
        let last = i + 1 == parts.len();
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(format!("{} is a symbolic link", display_path(&current)));
            }
            Ok(meta) if last && !meta.is_file() => {
                return Err(format!("{} is not a regular file", display_path(&current)));
            }
            Ok(meta) if !last && !meta.is_dir() => {
                return Err(format!("{} is not a folder", display_path(&current)));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("{}: {e}", display_path(&current))),
        }
    }
    Ok(())
}

/// sha256 of a Claude Code file on disk: `Ok(None)` only when nothing is
/// there; a link below the root, a folder in its place or a read error is
/// an `Err` (the caller keeps the file and says why).
pub fn read_sha(root: &Path, path: &Path) -> Result<Option<String>, String> {
    Ok(read_text(root, path)?.map(|bytes| super::lock::sha256_hex(&bytes)))
}

/// The bytes of a Claude Code file, with [`read_sha`]'s rules.
pub fn read_text(root: &Path, path: &Path) -> Result<Option<Vec<u8>>, String> {
    check_below_root(root, path)?;
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{} cannot be read: {e}", display_path(path))),
    }
}

/// Atomic write through a temporary file with a unique name (two engines
/// on one host may write the same file at once), never through a link.
pub fn write_file(root: &Path, dest: &Path, bytes: &[u8]) -> Result<(), String> {
    guard_test_path(dest);
    check_below_root(root, dest)?;
    let parent = dest
        .parent()
        .ok_or_else(|| format!("{} has no parent folder", dest.display()))?;
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("create_dir_all {}: {e}", display_path(parent)))?;
    // A link may have appeared while the folders were created.
    check_below_root(root, dest)?;
    let name = dest.file_name().unwrap_or_default().to_string_lossy();
    let tmp = parent.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let write = || -> std::io::Result<()> {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()
    };
    if let Err(e) = write() {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("write {}: {e}", display_path(&tmp)));
    }
    std::fs::rename(&tmp, dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!(
            "rename {} -> {}: {e}",
            display_path(&tmp),
            display_path(dest)
        )
    })
}

/// Delete a Claude Code file, never through a link. Missing is fine.
pub fn remove_file(root: &Path, path: &Path) -> Result<(), String> {
    guard_test_path(path);
    check_below_root(root, path)?;
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("delete {}: {e}", display_path(path))),
    }
}

/// Unit tests must never touch the real `~/.claude`: every write and delete
/// goes through here, and `KitsEnv::from_config` drops such a folder.
#[cfg(test)]
pub fn guard_test_path(path: &Path) {
    assert!(
        !is_in_real_claude_home(path),
        "a test tried to touch the real Claude Code folder: {}",
        path.display()
    );
}

#[cfg(not(test))]
pub fn guard_test_path(_path: &Path) {}

/// Is `path` inside the real `~/.claude` of the user running this process?
pub fn is_in_real_claude_home(path: &Path) -> bool {
    dirs::home_dir().is_some_and(|home| path.starts_with(home.join(".claude")))
}

// ───────────────────────── ownership marker ─────────────────────────

/// `<claude_skills_folder>/<name>/.iii-kit.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    pub kit: String,
    /// Absolute `kits.lock` paths of the projects that installed the folder.
    #[serde(default)]
    pub owners: Vec<String>,
}

/// A skill folder's marker as read from disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkerRead {
    Missing,
    Found(Marker),
    /// It exists but cannot be read or parsed (or is a link): its owners are
    /// unknown, so nothing in the folder is removed and the marker is never
    /// rewritten.
    Unreadable(String),
}

pub fn marker_path(folder: &Path) -> PathBuf {
    folder.join(MARKER_FILE)
}

fn marker_lock_path(folder: &Path) -> PathBuf {
    folder.join(format!("{MARKER_FILE}.lock"))
}

/// The marker of a skill folder, as it is on disk now.
pub fn read_marker(folder: &Path) -> MarkerRead {
    let path = marker_path(folder);
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return MarkerRead::Missing,
        Err(e) => return MarkerRead::Unreadable(format!("{}: {e}", display_path(&path))),
        Ok(meta) if !meta.is_file() => {
            return MarkerRead::Unreadable(format!(
                "{} is not a regular file",
                display_path(&path)
            ));
        }
        Ok(_) => {}
    }
    match std::fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice::<Marker>(&bytes) {
            Ok(m) if !m.kit.is_empty() => MarkerRead::Found(m),
            Ok(_) => MarkerRead::Unreadable(format!("{} names no kit", display_path(&path))),
            Err(e) => MarkerRead::Unreadable(format!("{}: {e}", display_path(&path))),
        },
        Err(e) => MarkerRead::Unreadable(format!("{}: {e}", display_path(&path))),
    }
}

/// The marker once no apply is changing it. An apply that holds the
/// folder's marker lock for more than a second leaves the owners unknown
/// (`Unreadable`), so a plan made meanwhile keeps the folder.
fn read_marker_settled(folder: &Path) -> MarkerRead {
    let lock = marker_lock_path(folder);
    match std::fs::symlink_metadata(&lock) {
        Err(_) => read_marker(folder),
        Ok(meta) if !meta.is_file() => {
            MarkerRead::Unreadable(format!("{} is not a regular file", display_path(&lock)))
        }
        Ok(_) => {
            let Ok(file) = std::fs::File::open(&lock) else {
                return read_marker(folder);
            };
            let deadline = std::time::Instant::now() + MARKER_READ_WAIT;
            loop {
                match file.try_lock_shared() {
                    Ok(()) => break,
                    Err(std::fs::TryLockError::WouldBlock)
                        if std::time::Instant::now() < deadline =>
                    {
                        std::thread::sleep(std::time::Duration::from_millis(25));
                    }
                    Err(std::fs::TryLockError::WouldBlock) => {
                        return MarkerRead::Unreadable(format!(
                            "{} is being updated by another apply",
                            display_path(&marker_path(folder))
                        ));
                    }
                    Err(std::fs::TryLockError::Error(_)) => break,
                }
            }
            read_marker(folder)
        }
    }
}

/// This project's `kits.lock` as recorded in markers (absolute).
pub fn owner_key(lock_path: &Path) -> String {
    std::path::absolute(lock_path)
        .unwrap_or_else(|_| lock_path.to_path_buf())
        .display()
        .to_string()
}

/// Why a marker could not be brought in line with an apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkerFail {
    /// Another apply has held the folder's marker lock for 5 seconds.
    Busy(String),
    /// The folder is not what the plan saw: another kit's now, a marker
    /// that cannot be read, files without a marker, a link.
    Changed(String),
    /// A disk error.
    Io(String),
}

impl MarkerFail {
    pub fn message(&self) -> &str {
        match self {
            Self::Busy(m) | Self::Changed(m) | Self::Io(m) => m,
        }
    }
}

/// Run `f` holding the folder's marker lock: an OS file lock (`flock`) on
/// `.iii-kit.json.lock`, released by the OS if the process dies, so a lock
/// is never stale. Waits up to 5 s. On Unix the lock file is deleted while
/// still held; a waiter that then gets the lock on the deleted file sees
/// that the path no longer names it and tries again.
fn with_marker_lock<T>(
    root: &Path,
    folder: &Path,
    f: impl FnOnce() -> Result<T, MarkerFail>,
) -> Result<T, MarkerFail> {
    let lock = marker_lock_path(folder);
    guard_test_path(&lock);
    let deadline = std::time::Instant::now() + MARKER_LOCK_WAIT;
    let file = loop {
        check_below_root(root, &lock).map_err(MarkerFail::Changed)?;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock)
            .map_err(|e| MarkerFail::Io(format!("{}: {e}", display_path(&lock))))?;
        match file.try_lock() {
            Ok(()) if same_file(&file, &lock) => break file,
            Ok(()) => continue,
            Err(std::fs::TryLockError::WouldBlock) => {
                if std::time::Instant::now() >= deadline {
                    return Err(MarkerFail::Busy(format!(
                        "{} is held by another apply",
                        display_path(&lock)
                    )));
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(std::fs::TryLockError::Error(e)) => {
                return Err(MarkerFail::Io(format!("lock {}: {e}", display_path(&lock))));
            }
        }
    };
    let out = f();
    #[cfg(unix)]
    {
        let _ = std::fs::remove_file(&lock);
    }
    drop(file);
    out
}

/// Does `path` still name the open `file`?
#[cfg(unix)]
fn same_file(file: &std::fs::File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (file.metadata(), std::fs::symlink_metadata(path)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

/// Without inode numbers the lock file is never deleted, so it always is.
#[cfg(not(unix))]
fn same_file(_file: &std::fs::File, _path: &Path) -> bool {
    true
}

/// Is the folder empty but for an ownership marker and its lock?
pub fn folder_is_free(folder: &Path) -> bool {
    match std::fs::read_dir(folder) {
        Ok(entries) => entries.flatten().all(|e| {
            let name = e.file_name();
            name == MARKER_FILE || name == format!("{MARKER_FILE}.lock").as_str()
        }),
        Err(_) => false,
    }
}

/// What an apply does with this project's ownership of a skill folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerOp {
    /// Before anything is written: record this project as an owner of a
    /// folder the apply writes into. `take`: the review chose overwrite
    /// for a folder that is not this kit's (another kit's marker, or files
    /// without one), so the marker becomes this kit's.
    Register { take: bool },
    /// After `kits.lock`: the project still has files there. `registered`:
    /// this apply registered it first, so a marker that went missing
    /// meanwhile is written again.
    Confirm { registered: bool },
    /// After `kits.lock`: the project let the folder go.
    Release,
}

/// Bring a skill folder's marker in line with this project, under the
/// folder's marker lock. Owners that are gone (their `kits.lock` deleted,
/// or no longer recording a file of the folder) are dropped on the way; an
/// owner whose lock cannot be read stays. The marker is deleted when no
/// owner is left. A marker that cannot be read is never rewritten.
pub fn update_owners(
    root: &Path,
    name: &str,
    kit: &str,
    lock_path: &Path,
    op: OwnerOp,
) -> Result<(), MarkerFail> {
    let folder = root.join(name);
    let marker = marker_path(&folder);
    guard_test_path(&folder);
    check_below_root(root, &marker).map_err(MarkerFail::Changed)?;
    if let OwnerOp::Register { .. } = op {
        std::fs::create_dir_all(&folder).map_err(|e| {
            MarkerFail::Io(format!("create_dir_all {}: {e}", display_path(&folder)))
        })?;
        check_below_root(root, &marker).map_err(MarkerFail::Changed)?;
    } else if !folder.is_dir() {
        return Ok(());
    }
    let me = owner_key(lock_path);
    let disp = display_path(&folder);
    let ours = |owners: Vec<String>| Marker {
        kit: kit.to_string(),
        owners,
    };
    with_marker_lock(root, &folder, || match (read_marker(&folder), op) {
        // Nothing to release from a marker nobody can read; it only ever
        // keeps the folder.
        (MarkerRead::Unreadable(_), OwnerOp::Release) => Ok(()),
        (MarkerRead::Unreadable(reason), _) => Err(MarkerFail::Changed(format!(
            "the ownership marker of {disp} cannot be read ({reason})"
        ))),
        (MarkerRead::Found(m), op) if m.kit == kit => {
            let mut next = m.clone();
            next.owners
                .retain(|o| o != &me && matches!(owner_state(o, kit, name), OwnerState::Live(_)));
            if op != OwnerOp::Release {
                next.owners.push(me.clone());
            }
            next.owners.sort();
            next.owners.dedup();
            if next.owners.is_empty() {
                remove_file(root, &marker).map_err(MarkerFail::Io)
            } else if next != m {
                write_marker(root, &marker, &next).map_err(MarkerFail::Io)
            } else {
                Ok(())
            }
        }
        (MarkerRead::Found(_), OwnerOp::Register { take: true }) => {
            write_marker(root, &marker, &ours(vec![me.clone()])).map_err(MarkerFail::Io)
        }
        (MarkerRead::Found(m), OwnerOp::Register { take: false }) => Err(MarkerFail::Changed(
            format!("{disp} now belongs to kit {}", m.kit),
        )),
        (MarkerRead::Found(m), OwnerOp::Confirm { registered: true }) => Err(MarkerFail::Changed(
            format!("kit {} took {disp} over during this apply", m.kit),
        )),
        (MarkerRead::Found(_), _) => Ok(()),
        (MarkerRead::Missing, OwnerOp::Register { take }) => {
            if take || folder_is_free(&folder) {
                write_marker(root, &marker, &ours(vec![me.clone()])).map_err(MarkerFail::Io)
            } else {
                Err(MarkerFail::Changed(format!(
                    "{disp} has files but no ownership marker"
                )))
            }
        }
        (MarkerRead::Missing, OwnerOp::Confirm { registered: true }) => {
            write_marker(root, &marker, &ours(vec![me.clone()])).map_err(MarkerFail::Io)
        }
        (MarkerRead::Missing, _) => Ok(()),
    })
}

fn write_marker(root: &Path, path: &Path, marker: &Marker) -> Result<(), String> {
    let mut bytes = serde_json::to_vec_pretty(marker).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    write_file(root, path, &bytes)
}

/// Another project that installed the same skill folder through the same kit
/// and still records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherOwner {
    /// The project folder (the directory of its `kits.lock`).
    pub project: PathBuf,
    /// Its installed version; `None` when its lock could not be read.
    pub version: Option<String>,
    /// Its recorded sha256 per Claude install path of this folder (empty
    /// when its lock could not be read).
    pub files: BTreeMap<String, String>,
}

impl OtherOwner {
    /// Its lock could not be read: version and files are unknown.
    pub fn unknown(&self) -> bool {
        self.version.is_none()
    }

    /// `~/projects/acme` for messages.
    pub fn display(&self) -> String {
        display_path(&self.project)
    }
}

/// What the marker says about a skill folder, from this project's view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderOwner {
    /// No marker.
    Unknown,
    /// A marker that cannot be read (or one an apply is changing): owners
    /// unknown.
    Unreadable(String),
    /// The marker names another kit.
    OtherKit(String),
    /// The marker names this kit; `others` are the live owners besides this
    /// project (empty: the folder was left by an earlier install).
    ThisKit { others: Vec<OtherOwner> },
}

/// Who owns `<root>/<name>`, as far as this project can tell.
pub fn folder_owner(root: &Path, name: &str, kit: &str, lock_path: &Path) -> FolderOwner {
    match read_marker_settled(&root.join(name)) {
        MarkerRead::Missing => FolderOwner::Unknown,
        MarkerRead::Unreadable(reason) => FolderOwner::Unreadable(reason),
        MarkerRead::Found(marker) if marker.kit != kit => FolderOwner::OtherKit(marker.kit),
        MarkerRead::Found(marker) => FolderOwner::ThisKit {
            others: live_owners(&marker, name, lock_path),
        },
    }
}

/// A marker owner, as its `kits.lock` tells.
enum OwnerState {
    /// Its `kits.lock` is gone, or no longer records a non-skipped file of
    /// the folder for this kit (the project was deleted, moved, or let go).
    Gone,
    Live(OtherOwner),
}

fn owner_state(owner: &str, kit: &str, name: &str) -> OwnerState {
    let path = Path::new(owner);
    let project = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let unknown = || {
        OwnerState::Live(OtherOwner {
            project: project.clone(),
            version: None,
            files: BTreeMap::new(),
        })
    };
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return OwnerState::Gone,
        Err(_) => return unknown(),
        Ok(_) => {}
    }
    let Ok(lock) = KitsLock::read(path) else {
        return unknown();
    };
    let Some(locked) = lock.kits.get(kit) else {
        return OwnerState::Gone;
    };
    let prefix = format!("{PATH_PREFIX}{name}/");
    let files: BTreeMap<String, String> = locked
        .files
        .iter()
        .filter(|(p, f)| p.starts_with(&prefix) && !f.skipped)
        .map(|(p, f)| (p.clone(), f.sha256.clone()))
        .collect();
    if files.is_empty() {
        return OwnerState::Gone;
    }
    OwnerState::Live(OtherOwner {
        project,
        version: Some(locked.version.clone()),
        files,
    })
}

/// The marker's owners other than this project that are still live. An
/// owner whose lock exists but cannot be read counts as live, with unknown
/// version and files.
fn live_owners(marker: &Marker, name: &str, lock_path: &Path) -> Vec<OtherOwner> {
    let me = owner_key(lock_path);
    marker
        .owners
        .iter()
        .filter(|o| **o != me)
        .filter_map(|o| match owner_state(o, &marker.kit, name) {
            OwnerState::Live(owner) => Some(owner),
            OwnerState::Gone => None,
        })
        .collect()
}

/// Remove `dir` and its empty parents, never `root` itself or anything
/// outside it. Stops at the first folder that is not empty (or is a link).
pub fn prune_empty(dir: &Path, root: &Path) {
    let mut current = Some(dir);
    while let Some(d) = current {
        if !d.starts_with(root) || d == root {
            break;
        }
        if std::fs::symlink_metadata(d).is_ok_and(|m| m.file_type().is_symlink()) {
            break;
        }
        if std::fs::remove_dir(d).is_err() {
            break;
        }
        current = d.parent();
    }
}

/// Copy a file the apply is about to replace to
/// `<backup_root>/<name>/<rest>` (outside the Claude Code folder, so Claude
/// Code never loads the copy as a skill). Returns the copy's path.
pub fn back_up(backup_root: &Path, install_path: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let (name, rest) = split_path(install_path)
        .ok_or_else(|| format!("{install_path} is not a Claude Code path"))?;
    let dest = backup_root.join(name).join(rest);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create_dir_all {}: {e}", parent.display()))?;
    }
    std::fs::write(&dest, bytes).map_err(|e| format!("write {}: {e}", dest.display()))?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK_MD: &str = "---\nname: iii-storage\ndescription: Uploads files.\n---\n# Storage\n";

    #[test]
    fn names_follow_the_agent_skills_rules() {
        for ok in ["iii-storage", "a", "x1-2y", &"a".repeat(64)] {
            assert!(validate_skill_name(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "Iii",
            "iii_storage",
            "-iii",
            "iii-",
            "iii--storage",
            "my-claude-skill",
            "anthropic-x",
            &"a".repeat(65),
        ] {
            assert!(validate_skill_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn skill_md_needs_matching_name_and_a_description() {
        assert!(validate_skill_md("iii-storage", OK_MD).is_ok());
        assert!(
            validate_skill_md("other", OK_MD)
                .unwrap_err()
                .contains("differs")
        );
        assert!(validate_skill_md("iii-storage", "# no frontmatter\n").is_err());
        assert!(
            validate_skill_md("iii-storage", "---\nname: iii-storage\n---\nx\n")
                .unwrap_err()
                .contains("description")
        );
        assert!(
            validate_skill_md(
                "iii-storage",
                "---\nname: iii-storage\ndescription: \"  \"\n---\n"
            )
            .is_err()
        );
        let long = format!(
            "---\nname: iii-storage\ndescription: {}\n---\n",
            "d".repeat(1025)
        );
        assert!(validate_skill_md("iii-storage", &long).is_err());
    }

    #[test]
    fn paths_map_between_source_and_install() {
        assert_eq!(
            path_for_source("skills/claude-code/iii-storage/SKILL.md").as_deref(),
            Some("claude-skills/iii-storage/SKILL.md")
        );
        assert_eq!(
            path_for_source("skills/claude-code/iii-storage/examples/upload.md").as_deref(),
            Some("claude-skills/iii-storage/examples/upload.md")
        );
        assert_eq!(path_for_source("skills/claude-code/stray.md"), None);
        assert_eq!(path_for_source("skills/tickets/flow.md"), None);
        assert_eq!(
            source_for_path("claude-skills/iii-storage/reference.md").as_deref(),
            Some("skills/claude-code/iii-storage/reference.md")
        );
        assert_eq!(
            id_for_path("claude-skills/iii-storage/SKILL.md").as_deref(),
            Some("iii-storage")
        );
        assert_eq!(
            id_for_path("claude-skills/iii-storage/examples/upload.md").as_deref(),
            Some("iii-storage/examples/upload")
        );
    }

    #[test]
    fn groups_keep_valid_folders_and_warn_about_the_rest() {
        let target = ClaudeTarget {
            enabled: true,
            folder: Some("/home/demo/.claude/skills".into()),
            display: Some("~/.claude/skills".into()),
            detected: true,
        };
        let files = [
            ("skills/claude-code/iii-storage/SKILL.md", OK_MD),
            ("skills/claude-code/iii-storage/reference.md", "# ref\n"),
            ("skills/claude-code/Bad_Name/SKILL.md", OK_MD),
            ("skills/claude-code/no-skill-md/notes.md", "# notes\n"),
            ("skills/claude-code/wrong-name/SKILL.md", OK_MD),
            ("skills/claude-code/stray.md", "# stray\n"),
            ("skills/tickets/flow.md", "# flow\n"),
        ];
        let (valid, issues) = skill_groups(files, &target);
        assert_eq!(valid.into_iter().collect::<Vec<_>>(), vec!["iii-storage"]);
        let paths: Vec<&str> = issues.iter().filter_map(|i| i.path.as_deref()).collect();
        assert_eq!(
            paths,
            vec![
                "claude-skills/stray.md",
                "claude-skills/Bad_Name/",
                "claude-skills/no-skill-md/",
                "claude-skills/wrong-name/",
            ]
        );
        assert!(issues.iter().all(|i| i.code == "claude_skill_invalid"));
        assert!(
            issues.iter().all(|i| !i.message.contains("/home/demo")),
            "messages use the display path"
        );
    }

    const KIT: &str = "iii/app-skills";

    /// A project's `kits.lock` that records `claude-skills/<folder>/SKILL.md`.
    fn owner_lock(path: &Path, folder: &str) -> PathBuf {
        use super::super::lock::{LockedFile, LockedKit};
        let mut lock = KitsLock::default();
        lock.kits.insert(
            KIT.into(),
            LockedKit {
                requested: "^1.0.0".into(),
                version: "1.0.0".into(),
                installed_at: "2026-11-27T00:00:00Z".into(),
                workers: BTreeMap::new(),
                files: [(
                    format!("{PATH_PREFIX}{folder}/SKILL.md"),
                    LockedFile {
                        sha256: "0".repeat(64),
                        skipped: false,
                    },
                )]
                .into(),
                ignored_versions: Vec::new(),
            },
        );
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        lock.write(path).unwrap();
        path.to_path_buf()
    }

    fn found(folder: &Path) -> Marker {
        match read_marker(folder) {
            MarkerRead::Found(m) => m,
            other => panic!("{other:?}"),
        }
    }

    const REGISTER: OwnerOp = OwnerOp::Register { take: false };

    #[test]
    fn markers_track_live_owners_and_vanish_with_the_last() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let folder = root.join("iii-storage");
        let a = owner_lock(&tmp.path().join("a/kits.lock"), "iii-storage");
        let b = owner_lock(&tmp.path().join("b/kits.lock"), "iii-storage");
        update_owners(&root, "iii-storage", KIT, &a, REGISTER).unwrap();
        update_owners(&root, "iii-storage", KIT, &b, REGISTER).unwrap();
        update_owners(
            &root,
            "iii-storage",
            KIT,
            &b,
            OwnerOp::Confirm { registered: false },
        )
        .unwrap();
        let m = found(&folder);
        assert_eq!(m.kit, KIT);
        assert_eq!(m.owners, vec![owner_key(&a), owner_key(&b)]);
        assert!(
            !marker_lock_path(&folder).exists(),
            "the lock file goes away"
        );
        update_owners(&root, "iii-storage", KIT, &a, OwnerOp::Release).unwrap();
        assert_eq!(found(&folder).owners, vec![owner_key(&b)]);
        update_owners(&root, "iii-storage", KIT, &b, OwnerOp::Release).unwrap();
        assert_eq!(read_marker(&folder), MarkerRead::Missing);
        assert!(!marker_lock_path(&folder).exists());
    }

    #[test]
    fn gone_owners_are_dropped_and_unreadable_ones_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let folder = root.join("iii-storage");
        let a = owner_lock(&tmp.path().join("a/kits.lock"), "iii-storage");
        let moved = owner_lock(&tmp.path().join("moved/kits.lock"), "iii-storage");
        let other = owner_lock(&tmp.path().join("other/kits.lock"), "iii-database");
        let broken = owner_lock(&tmp.path().join("broken/kits.lock"), "iii-storage");
        for lock in [&moved, &other, &broken] {
            update_owners(&root, "iii-storage", KIT, lock, REGISTER).unwrap();
        }
        // `moved` is gone, `other` records another folder, `broken` cannot be read.
        std::fs::remove_file(&moved).unwrap();
        std::fs::write(&broken, "version: [not a lock").unwrap();
        assert!(matches!(
            folder_owner(&root, "iii-storage", KIT, &a),
            FolderOwner::ThisKit { others } if others.len() == 1 && others[0].unknown()
        ));
        update_owners(&root, "iii-storage", KIT, &a, REGISTER).unwrap();
        assert_eq!(
            found(&folder).owners,
            vec![owner_key(&a), owner_key(&broken)]
        );
        // Releasing keeps the marker while an owner of unknown state is left.
        update_owners(&root, "iii-storage", KIT, &a, OwnerOp::Release).unwrap();
        assert_eq!(found(&folder).owners, vec![owner_key(&broken)]);
    }

    #[test]
    fn a_folder_is_taken_over_only_when_the_review_said_so() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let folder = root.join("iii-storage");
        let a = owner_lock(&tmp.path().join("a/kits.lock"), "iii-storage");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            marker_path(&folder),
            r#"{"kit":"acme/other","owners":["/nowhere/kits.lock"]}"#,
        )
        .unwrap();
        let err = update_owners(&root, "iii-storage", KIT, &a, REGISTER).unwrap_err();
        assert!(
            matches!(&err, MarkerFail::Changed(m) if m.contains("acme/other")),
            "{err:?}"
        );
        // Another kit's marker is not this kit's to confirm or release…
        update_owners(&root, "iii-storage", KIT, &a, OwnerOp::Release).unwrap();
        assert_eq!(found(&folder).kit, "acme/other");
        assert!(
            update_owners(
                &root,
                "iii-storage",
                KIT,
                &a,
                OwnerOp::Confirm { registered: true }
            )
            .is_err()
        );
        // …until an overwrite was chosen.
        update_owners(
            &root,
            "iii-storage",
            KIT,
            &a,
            OwnerOp::Register { take: true },
        )
        .unwrap();
        assert_eq!(found(&folder).kit, KIT);

        // Files without a marker: only an overwrite claims them.
        let other = root.join("iii-database");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("SKILL.md"), "mine").unwrap();
        assert!(matches!(
            update_owners(&root, "iii-database", KIT, &a, REGISTER),
            Err(MarkerFail::Changed(_))
        ));
        assert_eq!(read_marker(&other), MarkerRead::Missing);
        update_owners(
            &root,
            "iii-database",
            KIT,
            &a,
            OwnerOp::Register { take: true },
        )
        .unwrap();
        assert_eq!(found(&other).owners, vec![owner_key(&a)]);
    }

    #[test]
    fn an_unreadable_marker_is_never_rewritten() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let folder = root.join("iii-storage");
        let a = owner_lock(&tmp.path().join("a/kits.lock"), "iii-storage");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(marker_path(&folder), "{not json").unwrap();
        for op in [
            OwnerOp::Register { take: true },
            OwnerOp::Confirm { registered: true },
        ] {
            assert!(matches!(
                update_owners(&root, "iii-storage", KIT, &a, op),
                Err(MarkerFail::Changed(_))
            ));
        }
        update_owners(&root, "iii-storage", KIT, &a, OwnerOp::Release).unwrap();
        assert_eq!(
            std::fs::read_to_string(marker_path(&folder)).unwrap(),
            "{not json"
        );
        assert!(matches!(
            folder_owner(&root, "iii-storage", KIT, &a),
            FolderOwner::Unreadable(_)
        ));
    }

    #[test]
    fn a_held_marker_lock_is_busy_and_leaves_owners_unknown() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let folder = root.join("iii-storage");
        let a = owner_lock(&tmp.path().join("a/kits.lock"), "iii-storage");
        update_owners(&root, "iii-storage", KIT, &a, REGISTER).unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(marker_lock_path(&folder))
            .unwrap();
        held.lock().unwrap();
        assert!(matches!(
            update_owners(&root, "iii-storage", KIT, &a, OwnerOp::Release),
            Err(MarkerFail::Busy(_))
        ));
        assert!(matches!(
            folder_owner(&root, "iii-storage", KIT, &a),
            FolderOwner::Unreadable(r) if r.contains("another apply")
        ));
        held.unlock().unwrap();
        drop(held);
        update_owners(&root, "iii-storage", KIT, &a, OwnerOp::Release).unwrap();
        assert_eq!(read_marker(&folder), MarkerRead::Missing);
    }

    #[test]
    fn paths_from_a_lock_never_leave_the_skills_folder() {
        for bad in [
            "claude-skills/../x.md",
            "claude-skills/./SKILL.md",
            "claude-skills/iii-storage/../../x.md",
            "claude-skills/iii-storage//SKILL.md",
            "claude-skills/Bad/SKILL.md",
            "claude-skills/iii-storage",
        ] {
            assert_eq!(split_path(bad), None, "{bad}");
            assert_eq!(skill_of(bad), None, "{bad}");
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        assert!(check_below_root(&root, &root.join("../x.md")).is_err());
        assert!(
            check_below_root(&root, &root.join("a/./b.md")).is_ok(),
            "`.` is dropped by join"
        );
        assert!(check_below_root(&root, &root.join("a/../../b.md")).is_err());
        assert!(update_owners(&root, "..", KIT, &tmp.path().join("kits.lock"), REGISTER).is_err());
        assert!(!tmp.path().join(MARKER_FILE).exists());
    }

    #[cfg(unix)]
    #[test]
    fn links_below_the_root_are_never_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let real_root = tmp.path().join("real-claude-skills");
        std::fs::create_dir_all(real_root.join("mine")).unwrap();
        std::fs::write(real_root.join("mine/SKILL.md"), "mine").unwrap();
        // The root itself may be a link.
        let root = tmp.path().join("linked-root");
        std::os::unix::fs::symlink(&real_root, &root).unwrap();
        assert!(check_below_root(&root, &root.join("mine/SKILL.md")).is_ok());
        assert_eq!(
            read_sha(&root, &root.join("mine/SKILL.md")).unwrap(),
            Some(super::super::lock::sha256_hex(b"mine"))
        );
        // A linked skill folder or file below it is refused.
        std::os::unix::fs::symlink(real_root.join("mine"), real_root.join("iii-storage")).unwrap();
        let target = root.join("iii-storage/SKILL.md");
        assert!(
            read_sha(&root, &target)
                .unwrap_err()
                .contains("symbolic link")
        );
        assert!(write_file(&root, &target, b"kit").is_err());
        assert!(remove_file(&root, &target).is_err());
        assert_eq!(
            std::fs::read_to_string(real_root.join("mine/SKILL.md")).unwrap(),
            "mine"
        );
        std::fs::create_dir_all(real_root.join("x")).unwrap();
        std::os::unix::fs::symlink(
            real_root.join("mine/SKILL.md"),
            real_root.join("x/SKILL.md"),
        )
        .unwrap();
        assert!(read_sha(&root, &root.join("x/SKILL.md")).is_err());
        // A folder where a file should be is not "absent" either.
        std::fs::create_dir_all(real_root.join("y/SKILL.md")).unwrap();
        assert!(read_sha(&root, &root.join("y/SKILL.md")).is_err());
        assert_eq!(read_sha(&root, &root.join("z/SKILL.md")).unwrap(), None);
    }

    #[test]
    fn writes_use_unique_temporary_names() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let dest = root.join("iii-storage/SKILL.md");
        write_file(&root, &dest, b"one").unwrap();
        write_file(&root, &dest, b"two").unwrap();
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "two");
        let names: Vec<String> = std::fs::read_dir(root.join("iii-storage"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["SKILL.md"]);
    }

    #[test]
    #[should_panic(expected = "real Claude Code folder")]
    fn tests_cannot_write_the_real_claude_folder() {
        let home = dirs::home_dir().expect("a home directory");
        let root = home.join(".claude/skills");
        let _ = write_file(&root, &root.join("never/SKILL.md"), b"x");
    }

    #[test]
    fn prune_stops_at_the_root_and_at_non_empty_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("skills");
        std::fs::create_dir_all(root.join("a/b/c")).unwrap();
        std::fs::write(root.join("a/keep.md"), "x").unwrap();
        prune_empty(&root.join("a/b/c"), &root);
        assert!(!root.join("a/b").exists());
        assert!(root.join("a").exists());
        std::fs::remove_file(root.join("a/keep.md")).unwrap();
        prune_empty(&root.join("a"), &root);
        assert!(!root.join("a").exists());
        assert!(root.exists());
    }
}
