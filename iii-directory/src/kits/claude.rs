//! The coding agents' install targets: Claude Code's skills folder and the
//! one other agents share.
//!
//! A kit opts a skill in by folder: every directory directly under
//! `skills/claude-code/` is one skill in the Agent Skills format (`SKILL.md`
//! plus the skill's other `.md` files). Those files install as iii skills,
//! like every kit skill (`skills/<handle>/<kit>/claude-code/<name>/…`), and
//! once more per target that is on ([`FileTarget`]):
//!
//! * Claude Code: `claude_skills_folder` (default `~/.claude/skills`), with
//!   the logical install paths `claude-skills/<name>/<rest>`;
//! * every agent that reads the `~/.agents/skills` convention (Codex,
//!   OpenCode, Gemini CLI, …): `kit_agents_skills_folder` (default
//!   `~/.agents/skills`), as `agents-skills/<name>/<rest>`.
//!
//! A default folder is a target only when an agent that reads it was found
//! on this machine ([`claude_code_found`], [`agents_found`]): an agent that is
//! not here gets no copies and is never listed.
//!
//! These folders are shared by every project on the machine, so each
//! installed skill folder carries a small ownership marker,
//! `<skills folder>/<name>/.iii-kit.json`, listing the `kits.lock` of
//! every project that installed it through a kit. A removal then keeps files
//! another project still records, and a folder the kit does not own is a
//! plan decision rather than an overwrite.
//!
//! Names in this module say "Claude Code" where they predate the second
//! target; what they do is the same for both.

use crate::fx::{ClaudeSkillsFolder, KitAgentsSkillsFolder, ProjectFolder};
use iii_sdk::fx::{self as fxt, Fx};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::lock::KitsLock;
use super::plan::{FileTarget, Issue, KitsEnv};

/// Kit source folder whose sub-folders are Claude Code skills.
pub const SOURCE_PREFIX: &str = "skills/claude-code/";
/// Ownership marker inside an installed skill folder.
pub const MARKER_FILE: &str = ".iii-kit.json";
/// A skill's entry file.
pub const SKILL_FILE: &str = "SKILL.md";

const NAME_MAX_LEN: usize = 64;
/// How long a plan or an apply keeps trying a folder's marker that another
/// apply holds (shorter in tests). The waits are asynchronous.
pub const MARKER_LOCK_WAIT: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_millis(300)
} else {
    std::time::Duration::from_secs(5)
};
/// Pause between two tries.
pub const MARKER_RETRY: std::time::Duration = std::time::Duration::from_millis(25);
/// How long a registered owner counts as live before its `kits.lock` has
/// to say so: an apply registers before its files and writes `kits.lock`
/// last, Compose steps (up to 15 minutes each) included.
pub const PENDING_GRACE_SECS: u64 = 60 * 60;
const DESCRIPTION_MAX_LEN: usize = 1024;

impl FileTarget {
    /// Every target, in review order.
    pub const ALL: [Self; 2] = [Self::ClaudeCode, Self::AgentsSkills];

    /// Logical install-path prefix of the target's copies.
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-skills/",
            Self::AgentsSkills => "agents-skills/",
        }
    }

    /// The target an install path belongs to; `None` for the project's own
    /// files.
    pub fn of(path: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| path.starts_with(t.prefix()))
    }

    /// Who reads the folder, for messages ("installed for …").
    pub const fn readers(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::AgentsSkills => "other coding agents",
        }
    }

    /// The folder in messages when its path is unknown.
    const fn unnamed_folder(self) -> &'static str {
        match self {
            Self::ClaudeCode => "the Claude Code skills folder",
            Self::AgentsSkills => "the shared agent skills folder",
        }
    }
}

/// One installed skill folder: `<the target's folder>/<name>`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SkillFolder {
    pub target: FileTarget,
    pub name: String,
}

impl SkillFolder {
    /// The skill folder of an install path; `None` for the project's own
    /// files and for a path that is not a valid skill file.
    pub fn of(path: &str) -> Option<Self> {
        let (target, name, _) = split_path(path)?;
        Some(Self {
            target,
            name: name.to_string(),
        })
    }

    /// The install paths of its files start with this:
    /// `claude-skills/<name>/`. Also the folder's key in decisions, issues
    /// and stored plans.
    pub fn prefix(&self) -> String {
        format!("{}{}/", self.target.prefix(), self.name)
    }
}

/// Where a target's skills go on this host, as listings and plans show it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TargetFolder {
    /// Kits copy skills here: its folder is configured, and for the default
    /// folder an agent that reads it was found on this machine.
    pub enabled: bool,
    /// Absolute folder, `null` when disabled.
    pub folder: Option<String>,
    /// `folder` with the home directory written as `~`.
    pub display: Option<String>,
    /// The folder, or its parent (`~/.claude`), exists: the agent has run here.
    pub detected: bool,
    /// The agents found on this machine that read the folder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub readers: Vec<String>,
}

/// Every target on this host.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Targets {
    pub claude_code: TargetFolder,
    pub agents_skills: TargetFolder,
}

impl Targets {
    pub fn of(env: &KitsEnv) -> Self {
        let folder = |target: FileTarget| match env.target_root(target) {
            None => TargetFolder::default(),
            Some(root) => TargetFolder {
                enabled: true,
                folder: Some(root.display().to_string()),
                display: Some(display_path(root)),
                detected: root.is_dir() || root.parent().is_some_and(Path::is_dir),
                readers: match target {
                    FileTarget::ClaudeCode => vec!["Claude Code".to_string()],
                    FileTarget::AgentsSkills => env.agents_readers.clone(),
                },
            },
        };
        Self {
            claude_code: folder(FileTarget::ClaudeCode),
            agents_skills: folder(FileTarget::AgentsSkills),
        }
    }

    pub fn of_target(&self, target: FileTarget) -> &TargetFolder {
        match target {
            FileTarget::ClaudeCode => &self.claude_code,
            FileTarget::AgentsSkills => &self.agents_skills,
        }
    }

    /// The targets that are on.
    pub fn on(&self) -> impl Iterator<Item = FileTarget> + '_ {
        FileTarget::ALL
            .into_iter()
            .filter(|t| self.of_target(*t).enabled)
    }

    /// Is this the project's own file, or a copy in a target that is on?
    pub fn covers(&self, path: &str) -> bool {
        FileTarget::of(path).is_none_or(|t| self.of_target(t).enabled)
    }

    /// The target's folder for messages: `~/.claude/skills`, never a home path.
    pub fn shown_as(&self, target: FileTarget) -> &str {
        self.of_target(target)
            .display
            .as_deref()
            .unwrap_or(target.unnamed_folder())
    }

    /// `~/.claude/skills/<name>` for notes and messages.
    pub fn display_folder(&self, folder: &SkillFolder) -> String {
        format!("{}/{}", self.shown_as(folder.target), folder.name)
    }
}

// ───────────────────────── agents on this machine ───────────────────

/// Is Claude Code on this machine? It makes `~/.claude` on its first run.
pub fn claude_code_found(home: &Path) -> bool {
    home.join(".claude").is_dir()
}

/// The agents on this machine that load `~/.agents/skills` for the user, by
/// the folder each one keeps under the home. Their documentation says so:
/// Codex, OpenCode, Gemini CLI, GitHub Copilot CLI and pi. `~/.agents` itself
/// counts too (`Some` of an empty list): whoever made it uses the convention.
pub fn agents_found(home: &Path) -> Option<Vec<String>> {
    const READERS: [(&str, &str); 5] = [
        ("Codex", ".codex"),
        ("OpenCode", ".config/opencode"),
        ("Gemini CLI", ".gemini"),
        ("GitHub Copilot CLI", ".copilot"),
        ("pi", ".pi"),
    ];
    let found: Vec<String> = READERS
        .iter()
        .filter(|(_, folder)| home.join(folder).is_dir())
        .map(|(name, _)| name.to_string())
        .collect();
    (!found.is_empty() || home.join(".agents").is_dir()).then_some(found)
}

/// Do two paths name one folder (`~/.claude/skills` linked to
/// `~/.agents/skills`, a common setup)? The parts that do not exist yet are
/// compared as written.
pub fn same_folder(a: &Path, b: &Path) -> bool {
    fn resolved(path: &Path) -> PathBuf {
        for base in path.ancestors() {
            if let Ok(real) = std::fs::canonicalize(base)
                && let Ok(rest) = path.strip_prefix(base)
            {
                return real.join(rest);
            }
        }
        path.to_path_buf()
    }
    a == b || resolved(a) == resolved(b)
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

/// `claude-skills/<name>/<rest>` → `(target, name, rest)`, only for a valid
/// skill name and a plain relative `rest` (no `.`, `..` or empty segments):
/// an install path read back from a hand-edited `kits.lock` can never name a
/// folder outside the target's.
pub fn split_path(path: &str) -> Option<(FileTarget, &str, &str)> {
    let target = FileTarget::of(path)?;
    let tail = path.strip_prefix(target.prefix())?;
    let (name, rest) = tail.split_once('/')?;
    let plain = rest
        .split('/')
        .all(|s| !s.is_empty() && s != "." && s != ".." && !s.contains('\\'));
    (validate_skill_name(name).is_ok() && plain).then_some((target, name, rest))
}

/// Is this a file in one of the agents' folders (not the project's own)?
pub fn is_native_path(path: &str) -> bool {
    FileTarget::of(path).is_some()
}

/// The target's install path for a kit source, when the source sits in a
/// skill folder under `skills/claude-code/`.
pub fn path_for_source(target: FileTarget, source: &str) -> Option<String> {
    let (name, rest) = split_source(source)?;
    Some(format!("{}{name}/{rest}", target.prefix()))
}

/// Inverse of [`path_for_source`].
pub fn source_for_path(path: &str) -> Option<String> {
    let (_, name, rest) = split_path(path)?;
    Some(format!("{SOURCE_PREFIX}{name}/{rest}"))
}

/// Id of a target's file: the skill name for its `SKILL.md`, else
/// `<name>/<rest without .md>`.
pub fn id_for_path(path: &str) -> Option<String> {
    let (_, name, rest) = split_path(path)?;
    if rest == SKILL_FILE {
        return Some(name.to_string());
    }
    Some(format!(
        "{name}/{}",
        rest.strip_suffix(".md").unwrap_or(rest)
    ))
}

/// The skill folders a kit version ships for coding agents: valid folder
/// names, plus one `claude_skill_invalid` warning per folder (or stray file)
/// that cannot be installed for them (one for every target together, filed
/// under the first that is on). `files` are `(source, content)`.
pub fn skill_groups<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
    targets: &Targets,
) -> (BTreeSet<String>, Vec<Issue>) {
    let on: Vec<FileTarget> = targets.on().collect();
    let prefix = on
        .first()
        .map_or(FileTarget::ClaudeCode.prefix(), |t| t.prefix());
    let join = |parts: Vec<&str>| parts.join(" or ");
    let readers = join(on.iter().map(|t| t.readers()).collect());
    let folders_disp = join(on.iter().map(|t| targets.shown_as(*t)).collect());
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
                path: Some(format!("{prefix}{tail}")),
                message: format!(
                    "{source} is not inside a skill folder, so it is not installed for {readers} \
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
                path: Some(format!("{prefix}{name}/")),
                message: format!(
                    "{SOURCE_PREFIX}{name}/ is not a valid Claude Code skill ({reason}); it is not \
                     installed in {folders_disp} (it is still installed as an iii skill)."
                ),
            }),
        }
    }
    (valid, issues)
}

// ───────────────────────── safe disk access ─────────────────────────
//
// These folders are the user's, shared by every project on the
// machine. Their root may itself be a link (tmux account folders link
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
    match std::fs::read(path)
        .fx::<fxt::Read<ClaudeSkillsFolder>>()
        .fx::<fxt::Read<KitAgentsSkillsFolder>>()
    {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{} cannot be read: {e}", display_path(path))),
    }
}

/// Atomic write through a temporary file with a unique name (two engines
/// on one host may write the same file at once), never through a link.
pub fn write_file(root: &Path, dest: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = stage(root, dest, bytes)?;
    rename_staged(&tmp, dest)
}

/// [`write_file`], but only over what the caller judged (`expected`: its
/// sha256, `None` for no file): `Ok(false)`, with nothing written, when the
/// file is not that any more (someone saved it).
///
/// * A file that must not exist is created only if it still does not: a
///   hard link, or where the file system has none a rename that never
///   replaces ([`publish_new`]); without either the write fails, writing
///   nothing.
/// * A file that must hold `expected` is read again after the new bytes are
///   staged, right before the rename. **Limit:** an edit saved in the
///   instant between that last read and the rename is still replaced. No
///   portable OS operation renames only if the content is unchanged, and
///   editors take no lock the apply could wait on; callers back up every
///   edit they see and say so in their documentation.
pub fn replace_file(
    root: &Path,
    dest: &Path,
    bytes: &[u8],
    expected: Option<&str>,
) -> Result<bool, String> {
    let tmp = stage(root, dest, bytes)?;
    let discard_tmp = |tmp: &Path| {
        let _ = std::fs::remove_file(tmp)
            .fx::<fxt::Delete<ClaudeSkillsFolder>>()
            .fx::<fxt::Delete<KitAgentsSkillsFolder>>();
    };
    match expected {
        None => publish(&tmp, dest),
        Some(sha) => match read_sha(root, dest) {
            Ok(Some(now)) if now == sha => rename_staged(&tmp, dest).map(|()| true),
            Ok(_) => {
                discard_tmp(&tmp);
                Ok(false)
            }
            Err(e) => {
                discard_tmp(&tmp);
                Err(e)
            }
        },
    }
}

/// Move the staged `tmp` to `dest` only if nothing is there; `Ok(false)`: a
/// file is there now (see [`publish_new`]).
pub(crate) fn publish(tmp: &Path, dest: &Path) -> Result<bool, String> {
    publish_new(
        tmp,
        dest,
        |from, to| {
            std::fs::hard_link(from, to)
                .fx::<fxt::Write<ClaudeSkillsFolder>>()
                .fx::<fxt::Write<KitAgentsSkillsFolder>>()
        },
        rename_no_replace,
    )
}

/// Move the staged `tmp` to `dest` only if nothing is there: through `link`
/// (a hard link, which fails if a file appeared), or where the file system
/// has no links, through `rename`, a rename that never replaces
/// ([`rename_no_replace`]: Linux `renameat2(RENAME_NOREPLACE)`, macOS
/// `renameatx_np(RENAME_EXCL)`, which a file system may not support).
/// `Ok(false)`: a file is there now. Where neither works the write fails
/// and nothing is written: a plain rename could replace a file that
/// appeared after the last look. `tmp` never stays behind.
fn publish_new(
    tmp: &Path,
    dest: &Path,
    link: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
    rename: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<bool, String> {
    let discard_tmp = || {
        let _ = std::fs::remove_file(tmp)
            .fx::<fxt::Delete<ClaudeSkillsFolder>>()
            .fx::<fxt::Delete<KitAgentsSkillsFolder>>();
    };
    let link_error = match link(tmp, dest) {
        Ok(()) => {
            discard_tmp();
            return Ok(true);
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            discard_tmp();
            return Ok(false);
        }
        Err(e) => e,
    };
    match rename(tmp, dest) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            discard_tmp();
            Ok(false)
        }
        Err(e) => {
            discard_tmp();
            Err(format!(
                "{} was not created: this file system offers neither a hard link ({link_error}) \
                 nor a rename that never replaces ({e}), so nothing was written",
                display_path(dest)
            ))
        }
    }
}

/// Rename `from` to `to` unless `to` exists (`AlreadyExists` then).
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE)
        .fx::<fxt::Write<ClaudeSkillsFolder>>()
        .fx::<fxt::Write<KitAgentsSkillsFolder>>()
        .map_err(std::io::Error::from)
}

/// No rename that never replaces on this system.
#[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
fn rename_no_replace(_from: &Path, _to: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "not available on this system",
    ))
}

/// Write `bytes` to a new uniquely named file next to `dest`.
fn stage(root: &Path, dest: &Path, bytes: &[u8]) -> Result<PathBuf, String> {
    guard_test_path(dest);
    check_below_root(root, dest)?;
    let parent = dest
        .parent()
        .ok_or_else(|| format!("{} has no parent folder", dest.display()))?;
    std::fs::create_dir_all(parent)
        .fx::<fxt::Write<ClaudeSkillsFolder>>()
        .fx::<fxt::Write<KitAgentsSkillsFolder>>()
        .map_err(|e| format!("create_dir_all {}: {e}", display_path(parent)))?;
    // A link may have appeared while the folders were created.
    check_below_root(root, dest)?;
    let tmp = parent.join(crate::sources::staging_name(
        &dest.file_name().unwrap_or_default().to_string_lossy(),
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
    if let Err(e) = write()
        .fx::<fxt::Write<ClaudeSkillsFolder>>()
        .fx::<fxt::Write<KitAgentsSkillsFolder>>()
    {
        let _ = std::fs::remove_file(&tmp)
            .fx::<fxt::Delete<ClaudeSkillsFolder>>()
            .fx::<fxt::Delete<KitAgentsSkillsFolder>>();
        return Err(format!("write {}: {e}", display_path(&tmp)));
    }
    Ok(tmp)
}

fn rename_staged(tmp: &Path, dest: &Path) -> Result<(), String> {
    std::fs::rename(tmp, dest)
        .fx::<fxt::Write<ClaudeSkillsFolder>>()
        .fx::<fxt::Write<KitAgentsSkillsFolder>>()
        .map_err(|e| {
            let _ = std::fs::remove_file(tmp)
                .fx::<fxt::Delete<ClaudeSkillsFolder>>()
                .fx::<fxt::Delete<KitAgentsSkillsFolder>>();
            format!(
                "rename {} -> {}: {e}",
                display_path(tmp),
                display_path(dest)
            )
        })
}

/// Delete a Claude Code file, never through a link. Missing is fine.
pub fn remove_file(root: &Path, path: &Path) -> Result<(), String> {
    guard_test_path(path);
    check_below_root(root, path)?;
    match std::fs::remove_file(path)
        .fx::<fxt::Delete<ClaudeSkillsFolder>>()
        .fx::<fxt::Delete<KitAgentsSkillsFolder>>()
    {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("delete {}: {e}", display_path(path))),
    }
}

/// Unit tests must never touch the real `~/.claude` or `~/.agents`: every
/// write and delete goes through here, and `KitsEnv::from_config` drops such
/// a folder.
#[cfg(test)]
pub fn guard_test_path(path: &Path) {
    assert!(
        !is_in_real_agent_home(path),
        "a test tried to touch a real agent folder: {}",
        path.display()
    );
}

#[cfg(not(test))]
pub fn guard_test_path(_path: &Path) {}

/// Is `path` inside the real `~/.claude` or `~/.agents` of the user running
/// this process?
pub fn is_in_real_agent_home(path: &Path) -> bool {
    dirs::home_dir().is_some_and(|home| {
        path.starts_with(home.join(".claude")) || path.starts_with(home.join(".agents"))
    })
}

// ───────────────────────── ownership marker ─────────────────────────

/// `<the target's folder>/<name>/.iii-kit.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    pub kit: String,
    /// Absolute `kits.lock` paths of the projects that installed the folder.
    #[serde(default)]
    pub owners: Vec<String>,
    /// Owners an apply registered before writing (unix seconds): live until
    /// that apply confirms or releases them, or for [`PENDING_GRACE_SECS`]
    /// whatever their `kits.lock` says (it is written last).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pending: BTreeMap<String, u64>,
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
    /// An apply holds its lock right now: try again in a moment.
    Busy(String),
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
    match std::fs::read(&path)
        .fx::<fxt::Read<ClaudeSkillsFolder>>()
        .fx::<fxt::Read<KitAgentsSkillsFolder>>()
    {
        Ok(bytes) => match serde_json::from_slice::<Marker>(&bytes) {
            Ok(m) if !m.kit.is_empty() => MarkerRead::Found(m),
            Ok(_) => MarkerRead::Unreadable(format!("{} names no kit", display_path(&path))),
            Err(e) => MarkerRead::Unreadable(format!("{}: {e}", display_path(&path))),
        },
        Err(e) => MarkerRead::Unreadable(format!("{}: {e}", display_path(&path))),
    }
}

/// The marker when no apply is changing it, else `Busy` at once: callers
/// wait (asynchronously) and read again, never block a thread here.
fn read_marker_settled(folder: &Path) -> MarkerRead {
    let lock = marker_lock_path(folder);
    match std::fs::symlink_metadata(&lock) {
        Err(_) => read_marker(folder),
        Ok(meta) if !meta.is_file() => {
            MarkerRead::Unreadable(format!("{} is not a regular file", display_path(&lock)))
        }
        Ok(_) => {
            let Ok(file) = std::fs::File::open(&lock)
                .fx::<fxt::Read<ClaudeSkillsFolder>>()
                .fx::<fxt::Read<KitAgentsSkillsFolder>>()
            else {
                return read_marker(folder);
            };
            match file.try_lock_shared() {
                Ok(()) | Err(std::fs::TryLockError::Error(_)) => read_marker(folder),
                Err(std::fs::TryLockError::WouldBlock) => MarkerRead::Busy(format!(
                    "{} is being updated by another apply",
                    display_path(&marker_path(folder))
                )),
            }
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
    /// Another apply holds the folder's marker lock right now (callers try
    /// again for [`MARKER_LOCK_WAIT`]).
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
/// is never stale. Never waits: a lock another apply holds is `Busy` at
/// once (async callers retry). On Unix the lock file is deleted while still
/// held; a process that then gets the lock on the deleted file sees that
/// the path no longer names it and opens it again.
fn with_marker_lock<T>(
    root: &Path,
    folder: &Path,
    f: impl FnOnce() -> Result<T, MarkerFail>,
) -> Result<T, MarkerFail> {
    let lock = marker_lock_path(folder);
    guard_test_path(&lock);
    let file = loop {
        check_below_root(root, &lock).map_err(MarkerFail::Changed)?;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock)
            .fx::<fxt::Write<ClaudeSkillsFolder>>()
            .fx::<fxt::Write<KitAgentsSkillsFolder>>()
            .map_err(|e| MarkerFail::Io(format!("{}: {e}", display_path(&lock))))?;
        match file.try_lock() {
            Ok(()) if same_file(&file, &lock) => break file,
            Ok(()) => continue,
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(MarkerFail::Busy(format!(
                    "{} is held by another apply",
                    display_path(&lock)
                )));
            }
            Err(std::fs::TryLockError::Error(e)) => {
                return Err(MarkerFail::Io(format!("lock {}: {e}", display_path(&lock))));
            }
        }
    };
    let out = f();
    #[cfg(unix)]
    {
        let _ = std::fs::remove_file(&lock)
            .fx::<fxt::Delete<ClaudeSkillsFolder>>()
            .fx::<fxt::Delete<KitAgentsSkillsFolder>>();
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

/// Does the folder hold nothing but an ownership marker, its lock, staging
/// files a crashed write left (`.<file>.<pid>.<uuid>.tmp`) and folders with
/// nothing else in them?
pub fn folder_is_free(folder: &Path) -> bool {
    fn free(dir: &Path, top: bool, depth: usize) -> bool {
        if depth > 16 {
            return false;
        }
        let Ok(entries) = std::fs::read_dir(dir)
            .fx::<fxt::Read<ClaudeSkillsFolder>>()
            .fx::<fxt::Read<KitAgentsSkillsFolder>>()
        else {
            return false;
        };
        entries.into_iter().all(|e| {
            let Ok(e) = e else { return false };
            let name = e.file_name();
            let name = name.to_string_lossy();
            let Ok(kind) = e.file_type() else {
                return false;
            };
            if kind.is_dir() {
                return free(&e.path(), false, depth + 1);
            }
            kind.is_file()
                && ((top && (name == MARKER_FILE || name == format!("{MARKER_FILE}.lock")))
                    || crate::sources::is_staging_name(&name))
        })
    }
    free(folder, true, 0)
}

/// Seconds since the epoch, now.
fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// What an apply does with this project's ownership of a skill folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerOp {
    /// Before anything is written: record this project as a pending owner
    /// of a folder the apply writes into ([`register_owner`]). `take`: the review
    /// chose overwrite for a folder that is not this kit's (another kit's
    /// marker, or files without one), so the marker becomes this kit's.
    Register { take: bool },
    /// After `kits.lock`: the project still has files there. `registered`:
    /// this apply registered it first, so a marker that went missing
    /// meanwhile is written again.
    Confirm { registered: bool },
    /// After `kits.lock`: the project let the folder go.
    Release,
}

/// What [`register_owner`] changed, so a failed apply can put it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    pub skill: SkillFolder,
    /// The marker before (`None`: there was none).
    before: Option<Marker>,
    /// The marker this registration wrote.
    after: Marker,
    /// The skill folder did not exist.
    created_folder: bool,
}

/// The marker with this project's ownership brought in line with `op`, owners
/// that are gone dropped on the way. `None`: no owner is left.
fn next_marker(m: &Marker, skill: &SkillFolder, me: &str, op: OwnerOp) -> Option<Marker> {
    let mut next = m.clone();
    next.owners.retain(|o| {
        o != me
            && matches!(
                owner_state(o, &m.kit, skill, m.pending.get(o).copied()),
                OwnerState::Live(_)
            )
    });
    next.pending.retain(|o, _| next.owners.contains(o));
    match op {
        OwnerOp::Release => {}
        OwnerOp::Register { .. } => {
            next.owners.push(me.to_string());
            next.pending.insert(me.to_string(), now_secs());
        }
        OwnerOp::Confirm { .. } => next.owners.push(me.to_string()),
    }
    next.owners.sort();
    next.owners.dedup();
    (!next.owners.is_empty()).then_some(next)
}

/// Whose folder a registration may take over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takeover<'a> {
    /// None: the folder must be free or this kit's.
    No,
    /// The folder as the review saw it: another kit's marker (`Some(kit)`),
    /// or files without a marker (`None`). A marker that names anyone else
    /// now is `Changed`.
    Reviewed(Option<&'a str>),
    /// Whoever it belongs to now.
    Any,
}

/// Record this project as a pending owner of `<root>/<name>` before an
/// apply writes into it (creating the folder), under the marker lock. A
/// folder that is not this kit's (another kit's marker, files without a
/// marker, a marker that cannot be read) is `Changed`, unless `take` (the
/// review chose overwrite) makes the marker this kit's.
pub fn register_owner(
    root: &Path,
    skill: &SkillFolder,
    kit: &str,
    lock_path: &Path,
    take: bool,
) -> Result<Registration, MarkerFail> {
    let takeover = if take { Takeover::Any } else { Takeover::No };
    register_taking(root, skill, kit, lock_path, takeover)
}

/// [`register_owner`] with the owner a reviewed overwrite was decided against:
/// the marker becomes this kit's only while the folder still belongs to
/// that owner (or its marker went away).
pub fn register_taking(
    root: &Path,
    skill: &SkillFolder,
    kit: &str,
    lock_path: &Path,
    takeover: Takeover<'_>,
) -> Result<Registration, MarkerFail> {
    let take = takeover != Takeover::No;
    let folder = root.join(&skill.name);
    let marker = marker_path(&folder);
    guard_test_path(&folder);
    check_below_root(root, &marker).map_err(MarkerFail::Changed)?;
    let created_folder = !folder.exists();
    std::fs::create_dir_all(&folder)
        .fx::<fxt::Write<ClaudeSkillsFolder>>()
        .fx::<fxt::Write<KitAgentsSkillsFolder>>()
        .map_err(|e| MarkerFail::Io(format!("create_dir_all {}: {e}", display_path(&folder))))?;
    check_below_root(root, &marker).map_err(MarkerFail::Changed)?;
    let me = owner_key(lock_path);
    let disp = display_path(&folder);
    let fresh = || Marker {
        kit: kit.to_string(),
        owners: vec![me.clone()],
        pending: [(me.clone(), now_secs())].into(),
    };
    let op = OwnerOp::Register { take };
    let out = with_marker_lock(root, &folder, || {
        let (before, after) = match read_marker(&folder) {
            MarkerRead::Unreadable(reason) | MarkerRead::Busy(reason) => {
                return Err(MarkerFail::Changed(format!(
                    "the ownership marker of {disp} cannot be read ({reason})"
                )));
            }
            MarkerRead::Found(m) if m.kit == kit => {
                let next = next_marker(&m, skill, &me, op).unwrap_or_else(fresh);
                (Some(m), next)
            }
            MarkerRead::Found(m)
                if takeover == Takeover::Any
                    || takeover == Takeover::Reviewed(Some(m.kit.as_str())) =>
            {
                (Some(m), fresh())
            }
            MarkerRead::Found(m) => {
                return Err(MarkerFail::Changed(format!(
                    "{disp} now belongs to kit {}",
                    m.kit
                )));
            }
            MarkerRead::Missing if take || folder_is_free(&folder) => (None, fresh()),
            MarkerRead::Missing => {
                return Err(MarkerFail::Changed(format!(
                    "{disp} has files but no ownership marker"
                )));
            }
        };
        write_marker(root, &marker, &after).map_err(MarkerFail::Io)?;
        Ok(Registration {
            skill: skill.clone(),
            before,
            after,
            created_folder,
        })
    });
    if out.is_err() && created_folder {
        prune_empty(&folder, root);
    }
    out
}

/// Put back what [`register_owner`] changed, for an apply that stops before it
/// writes anything: the marker as it was when it still is what the
/// registration wrote; otherwise only this project's registration is taken
/// out (another apply changed the marker since).
pub fn undo_registration(
    root: &Path,
    kit: &str,
    lock_path: &Path,
    reg: &Registration,
) -> Result<(), MarkerFail> {
    let folder = root.join(&reg.skill.name);
    let marker = marker_path(&folder);
    guard_test_path(&folder);
    check_below_root(root, &marker).map_err(MarkerFail::Changed)?;
    if !folder.is_dir() {
        return Ok(());
    }
    let me = owner_key(lock_path);
    let had_me = reg
        .before
        .as_ref()
        .is_some_and(|b| b.kit == kit && b.owners.contains(&me));
    with_marker_lock(root, &folder, || match read_marker(&folder) {
        MarkerRead::Found(current) if current == reg.after => match &reg.before {
            Some(before) => write_marker(root, &marker, before).map_err(MarkerFail::Io),
            None => remove_file(root, &marker).map_err(MarkerFail::Io),
        },
        MarkerRead::Found(mut current) if current.kit == kit => {
            current.pending.remove(&me);
            if !had_me {
                current.owners.retain(|o| o != &me);
            }
            if current.owners.is_empty() {
                remove_file(root, &marker).map_err(MarkerFail::Io)
            } else {
                write_marker(root, &marker, &current).map_err(MarkerFail::Io)
            }
        }
        _ => Ok(()),
    })?;
    if reg.created_folder {
        prune_empty(&folder, root);
    }
    Ok(())
}

/// Bring a skill folder's marker in line with this project, under the
/// folder's marker lock. Owners that are gone (see [`owner_state`]) are
/// dropped on the way; the marker is deleted when no owner is left. A
/// marker that cannot be read is never rewritten.
pub fn update_owners(
    root: &Path,
    skill: &SkillFolder,
    kit: &str,
    lock_path: &Path,
    op: OwnerOp,
) -> Result<(), MarkerFail> {
    if let OwnerOp::Register { take } = op {
        return register_owner(root, skill, kit, lock_path, take).map(|_| ());
    }
    let folder = root.join(&skill.name);
    let marker = marker_path(&folder);
    guard_test_path(&folder);
    check_below_root(root, &marker).map_err(MarkerFail::Changed)?;
    if !folder.is_dir() {
        return Ok(());
    }
    let me = owner_key(lock_path);
    let disp = display_path(&folder);
    with_marker_lock(root, &folder, || match (read_marker(&folder), op) {
        // Nothing to release from a marker nobody can read; it only ever
        // keeps the folder.
        (MarkerRead::Unreadable(_) | MarkerRead::Busy(_), OwnerOp::Release) => Ok(()),
        (MarkerRead::Unreadable(reason) | MarkerRead::Busy(reason), _) => Err(MarkerFail::Changed(
            format!("the ownership marker of {disp} cannot be read ({reason})"),
        )),
        // Releasing a folder this project never owned (one it kept) leaves
        // the marker exactly as it is.
        (MarkerRead::Found(m), OwnerOp::Release)
            if !m.owners.contains(&me) && !m.pending.contains_key(&me) =>
        {
            Ok(())
        }
        (MarkerRead::Found(m), op) if m.kit == kit => match next_marker(&m, skill, &me, op) {
            None => remove_file(root, &marker).map_err(MarkerFail::Io),
            Some(next) if next != m => write_marker(root, &marker, &next).map_err(MarkerFail::Io),
            Some(_) => Ok(()),
        },
        (MarkerRead::Found(m), OwnerOp::Confirm { registered: true }) => Err(MarkerFail::Changed(
            format!("kit {} took {disp} over during this apply", m.kit),
        )),
        (MarkerRead::Found(_), _) => Ok(()),
        (MarkerRead::Missing, OwnerOp::Confirm { registered: true }) => {
            let fresh = Marker {
                kit: kit.to_string(),
                owners: vec![me.clone()],
                pending: BTreeMap::new(),
            };
            write_marker(root, &marker, &fresh).map_err(MarkerFail::Io)
        }
        (MarkerRead::Missing, _) => Ok(()),
    })
}

fn write_marker(root: &Path, path: &Path, marker: &Marker) -> Result<(), String> {
    let mut bytes = serde_json::to_vec_pretty(marker).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    write_file(root, path, &bytes)
}

/// What a plan saw of a skill folder it may delete files from, so the apply
/// can tell whether someone started using the folder since.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FolderView {
    /// The kit its marker named; `None`: no marker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kit: Option<String>,
    /// The live owners besides this project (`kits.lock` paths).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub others: BTreeSet<String>,
    /// Per install path of this folder whose row told that another owner
    /// uses it, the owners using it then (one whose files could not be
    /// told uses all of them). Kept with the plan, never sent: an explicit
    /// `remove` of one of these was made knowing those owners use it, and
    /// only those.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[schemars(skip)]
    pub shared_by: KnownUse,
}

/// Per install path an apply deletes from a skill folder, the other owners
/// (`kits.lock` paths) the review told were using it (none: it told of no
/// other use).
pub type KnownUse = BTreeMap<String, BTreeSet<String>>;

impl FolderView {
    /// `None` for a marker that cannot be read or is busy: such a folder is
    /// never deleted from.
    pub fn of(owner: &FolderOwner, kit: &str) -> Option<Self> {
        match owner {
            FolderOwner::Unknown => Some(Self::default()),
            FolderOwner::OtherKit(other) => Some(Self {
                kit: Some(other.clone()),
                ..Self::default()
            }),
            FolderOwner::ThisKit { others } => Some(Self {
                kit: Some(kit.to_string()),
                others: others.iter().map(|o| o.key.clone()).collect(),
                ..Self::default()
            }),
            FolderOwner::Unreadable(_) | FolderOwner::Busy(_) => None,
        }
    }
}

/// Why the files of `<root>/<name>` must stay, judged now (under the marker
/// lock) against what the plan saw (`seen`; `None`: the plan recorded
/// nothing, so only a folder this kit's marker names with no other live
/// owner is deleted from). `None`: nobody the review did not know about
/// uses the folder, and no owner it knew now records one of the files being
/// deleted (`deleted`) or may be writing it (its files cannot be told, or
/// its apply is under way: its `kits.lock` may not list yet what it
/// writes), unless the review told that this owner uses that file.
fn removal_blocker(
    folder: &Path,
    skill: &SkillFolder,
    kit: &str,
    lock_path: &Path,
    seen: Option<&FolderView>,
    deleted: &KnownUse,
) -> Option<String> {
    match read_marker(folder) {
        MarkerRead::Unreadable(reason) | MarkerRead::Busy(reason) => Some(format!(
            "its ownership marker cannot be read ({reason}), so another project may use it"
        )),
        MarkerRead::Missing => match seen {
            Some(v) if v.kit.is_none() => None,
            _ => Some(
                "its ownership marker is gone, so another project may still use it".to_string(),
            ),
        },
        MarkerRead::Found(m) if m.kit != kit => match seen {
            Some(v) if v.kit.as_deref() == Some(m.kit.as_str()) => None,
            _ => Some(format!("it now belongs to {}", m.kit)),
        },
        MarkerRead::Found(m) => {
            let known = seen
                .filter(|v| v.kit.as_deref() == Some(kit))
                .map(|v| &v.others);
            live_owners(&m, skill, lock_path)
                .into_iter()
                .find(|o| {
                    !known.is_some_and(|k| k.contains(&o.key))
                        || deleted.iter().any(|(path, users)| {
                            (o.may_use_any() || o.files.contains_key(path))
                                && !users.contains(&o.key)
                        })
                })
                .map(|o| format!("also installed by {}", o.describe()))
        }
    }
}

/// Before an apply deletes from `<root>/<name>`: `Some(why)` when someone
/// the plan did not know about uses it now (see [`removal_blocker`]).
pub fn check_removal(
    root: &Path,
    skill: &SkillFolder,
    kit: &str,
    lock_path: &Path,
    seen: Option<&FolderView>,
    deleted: &KnownUse,
) -> Result<Option<String>, MarkerFail> {
    let folder = root.join(&skill.name);
    check_below_root(root, &marker_path(&folder)).map_err(MarkerFail::Changed)?;
    if !folder.is_dir() {
        return Ok(None);
    }
    with_marker_lock(root, &folder, || {
        Ok(removal_blocker(
            &folder, skill, kit, lock_path, seen, deleted,
        ))
    })
}

/// What [`remove_files_if_unused`] did, file by file. Filled as it goes, so
/// a failure part-way still says what is already gone.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Removal {
    /// Deleted, or already gone.
    pub removed: Vec<PathBuf>,
    /// Kept: its bytes are not the ones the review saw any more (the
    /// sha256 they had when it was kept).
    pub changed: Vec<(PathBuf, String)>,
}

/// Delete `files` (below `<root>/<name>`, each with the sha256 the review
/// saw) and the folders they leave empty, holding the folder's marker lock,
/// unless someone the plan did not know about uses the folder now: then
/// nothing is deleted and the reason comes back. No other apply can
/// register in between. Each file is read again right before it is deleted
/// and kept when its bytes changed (`done.changed`). **Limit:** an edit saved
/// in the instant between that read and the deletion is still deleted, as
/// [`replace_file`] says for replacements.
#[allow(clippy::too_many_arguments)]
pub fn remove_files_if_unused(
    root: &Path,
    skill: &SkillFolder,
    kit: &str,
    lock_path: &Path,
    seen: Option<&FolderView>,
    files: &[(PathBuf, Option<String>)],
    deleted: &KnownUse,
    done: &mut Removal,
) -> Result<Option<String>, MarkerFail> {
    let folder = root.join(&skill.name);
    check_below_root(root, &marker_path(&folder)).map_err(MarkerFail::Changed)?;
    if !folder.is_dir() {
        done.removed.extend(files.iter().map(|(f, _)| f.clone()));
        return Ok(None);
    }
    with_marker_lock(root, &folder, || {
        if let Some(why) = removal_blocker(&folder, skill, kit, lock_path, seen, deleted) {
            return Ok(Some(why));
        }
        for (file, reviewed) in files {
            match read_sha(root, file).map_err(MarkerFail::Io)? {
                None => {}
                Some(now) if Some(&now) == reviewed.as_ref() => {
                    remove_file(root, file).map_err(MarkerFail::Io)?;
                }
                Some(now) => {
                    done.changed.push((file.clone(), now));
                    continue;
                }
            }
            done.removed.push(file.clone());
            if let Some(parent) = file.parent()
                && parent != folder
            {
                prune_empty(parent, &folder);
            }
        }
        Ok(None)
    })
}

/// Why an owner's version and files are unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnknownOwner {
    /// Its `kits.lock` exists but cannot be read.
    LockUnreadable,
    /// Its project folder cannot be reached (moved or deleted, on a disk
    /// that is not mounted, no permission).
    Unreachable,
    /// An apply registered it and has not written its `kits.lock` yet.
    Installing,
}

/// Another project that installed the same skill folder through the same kit
/// and still records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherOwner {
    /// Its `kits.lock` path as the marker records it.
    pub key: String,
    /// The project folder (the directory of its `kits.lock`).
    pub project: PathBuf,
    /// Its installed version; `None` when unknown (see `why_unknown`).
    pub version: Option<String>,
    /// The sha256 it recorded per install path of this folder, as this
    /// project names the paths (empty when unknown). More than one where its
    /// own targets record different versions of the file.
    pub files: BTreeMap<String, BTreeSet<String>>,
    pub why_unknown: Option<UnknownOwner>,
    /// An apply of it registered and has not confirmed yet (within the
    /// grace period): its `kits.lock`, if any, may not list yet what it is
    /// writing.
    pub installing: bool,
}

impl OtherOwner {
    /// Its version and files are unknown.
    pub fn unknown(&self) -> bool {
        self.version.is_none()
    }

    /// It installed `path` with these bytes.
    pub fn wrote(&self, path: &str, sha: &str) -> bool {
        self.files.get(path).is_some_and(|shas| shas.contains(sha))
    }

    /// Any file of the folder may be its: its files are unknown, or its
    /// apply is under way. Its recorded files never prove one unused then.
    pub fn may_use_any(&self) -> bool {
        self.unknown() || self.installing
    }

    /// `~/projects/acme` for messages.
    pub fn display(&self) -> String {
        display_path(&self.project)
    }

    /// `~/projects/acme (1.1.0)`, or why its version is unknown.
    pub fn describe(&self) -> String {
        let what = match (&self.version, self.why_unknown) {
            _ if self.installing => "installing it right now".into(),
            (Some(v), _) => v.clone(),
            (None, Some(UnknownOwner::Installing)) => "installing it right now".into(),
            (None, Some(UnknownOwner::Unreachable)) => "its folder cannot be reached".into(),
            (None, _) => "its kits.lock cannot be read".into(),
        };
        format!("{} ({what})", self.display())
    }
}

/// What the marker says about a skill folder, from this project's view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderOwner {
    /// No marker.
    Unknown,
    /// A marker that cannot be read: owners unknown.
    Unreadable(String),
    /// An apply is changing the marker right now: ask again in a moment.
    Busy(String),
    /// The marker names another kit.
    OtherKit(String),
    /// The marker names this kit; `others` are the live owners besides this
    /// project (empty: the folder was left by an earlier install).
    ThisKit { others: Vec<OtherOwner> },
}

/// Who owns `<root>/<name>`, as far as this project can tell.
pub fn folder_owner(root: &Path, skill: &SkillFolder, kit: &str, lock_path: &Path) -> FolderOwner {
    match read_marker_settled(&root.join(&skill.name)) {
        MarkerRead::Missing => FolderOwner::Unknown,
        MarkerRead::Unreadable(reason) => FolderOwner::Unreadable(reason),
        MarkerRead::Busy(reason) => FolderOwner::Busy(reason),
        MarkerRead::Found(marker) if marker.kit != kit => FolderOwner::OtherKit(marker.kit),
        MarkerRead::Found(marker) => FolderOwner::ThisKit {
            others: live_owners(&marker, skill, lock_path),
        },
    }
}

/// A marker owner, as its `kits.lock` tells.
enum OwnerState {
    /// Certainly not using the folder: its `kits.lock` is absent from a
    /// project folder that exists, or no longer records a non-skipped file
    /// of the folder for this kit — and no registration of the last
    /// [`PENDING_GRACE_SECS`] says it is installing.
    Gone,
    Live(OtherOwner),
}

/// Is `owner` using the folder? Anything uncertain (an unreadable lock, a
/// project folder that cannot be reached, a registration still pending)
/// counts as live with an unknown version: only a sure answer lets files go.
fn owner_state(owner: &str, kit: &str, skill: &SkillFolder, pending: Option<u64>) -> OwnerState {
    let path = Path::new(owner);
    let project = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let unknown = |why: UnknownOwner| {
        OwnerState::Live(OtherOwner {
            key: owner.to_string(),
            project: project.clone(),
            version: None,
            files: BTreeMap::new(),
            why_unknown: Some(why),
            installing: why == UnknownOwner::Installing,
        })
    };
    let installing = pending.is_some_and(|t| now_secs().saturating_sub(t) < PENDING_GRACE_SECS);
    let gone = || {
        if installing {
            unknown(UnknownOwner::Installing)
        } else {
            OwnerState::Gone
        }
    };
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // Absent for sure only when its folder is there to say so.
            return match std::fs::metadata(&project) {
                Ok(meta) if meta.is_dir() && path.is_absolute() => gone(),
                _ => unknown(UnknownOwner::Unreachable),
            };
        }
        Err(_) => return unknown(UnknownOwner::Unreachable),
        Ok(_) => {}
    }
    let Ok(lock) = KitsLock::read_lock_file(path) else {
        return unknown(UnknownOwner::LockUnreadable);
    };
    let Some(locked) = lock.kits.get(kit) else {
        return gone();
    };
    // Its settings may reach this folder as another target (its
    // `claude_skills_folder` is this project's `kit_agents_skills_folder`),
    // and the marker does not say which: whatever it records of this skill,
    // for any target, counts. That keeps a file too many, never too few.
    let mut files: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (path, file) in &locked.files {
        if let Some((_, name, rest)) = split_path(path)
            && name == skill.name
            && !file.skipped
        {
            files
                .entry(format!("{}{rest}", skill.prefix()))
                .or_default()
                .insert(file.sha256.clone());
        }
    }
    if files.is_empty() {
        return gone();
    }
    OwnerState::Live(OtherOwner {
        key: owner.to_string(),
        project,
        version: Some(locked.version.clone()),
        files,
        why_unknown: None,
        installing,
    })
}

/// The marker's owners other than this project that are still live (see
/// [`owner_state`]).
fn live_owners(marker: &Marker, skill: &SkillFolder, lock_path: &Path) -> Vec<OtherOwner> {
    let me = owner_key(lock_path);
    marker
        .owners
        .iter()
        .filter(|o| **o != me)
        .filter_map(
            |o| match owner_state(o, &marker.kit, skill, marker.pending.get(o).copied()) {
                OwnerState::Live(owner) => Some(owner),
                OwnerState::Gone => None,
            },
        )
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
        if std::fs::remove_dir(d)
            .fx::<fxt::Delete<ClaudeSkillsFolder>>()
            .fx::<fxt::Delete<KitAgentsSkillsFolder>>()
            .is_err()
        {
            break;
        }
        current = d.parent();
    }
}

/// Copy a file the apply is about to replace to
/// `<backup_root>/<name>/<rest>` (outside the agents' folders, so no agent
/// ever loads the copy as a skill). Returns the copy's path.
pub fn back_up_skill(
    backup_root: &Path,
    install_path: &str,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    let mut dest = backup_path(backup_root, install_path)
        .ok_or_else(|| format!("{install_path} is not a skill file of a coding agent"))?;
    // A second copy for the same plan (the file changed again while it was
    // being replaced) never overwrites the first.
    if std::fs::read(&dest)
        .fx::<fxt::Read<ProjectFolder>>()
        .is_ok_and(|old| old != bytes)
    {
        let sha = super::lock::sha256_hex(bytes);
        let mut file = dest.file_name().unwrap_or_default().to_os_string();
        file.push(format!(".{}", &sha[..8]));
        dest.set_file_name(file);
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .fx::<fxt::Write<ProjectFolder>>()
            .map_err(|e| format!("create_dir_all {}: {e}", parent.display()))?;
    }
    std::fs::write(&dest, bytes)
        .fx::<fxt::Write<ProjectFolder>>()
        .map_err(|e| format!("write {}: {e}", dest.display()))?;
    Ok(dest)
}

/// Where [`back_up_skill`] first copies a file for a plan: a folder per target, so
/// the copies of one skill never meet (Claude Code's has no folder of its
/// own, as before there was a second target).
fn backup_path(backup_root: &Path, install_path: &str) -> Option<PathBuf> {
    let (target, name, rest) = split_path(install_path)?;
    let root = match target {
        FileTarget::ClaudeCode => backup_root.to_path_buf(),
        FileTarget::AgentsSkills => backup_root.join("agents-skills"),
    };
    Some(root.join(name).join(rest))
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
            path_for_source(
                FileTarget::ClaudeCode,
                "skills/claude-code/iii-storage/SKILL.md"
            )
            .as_deref(),
            Some("claude-skills/iii-storage/SKILL.md")
        );
        assert_eq!(
            path_for_source(
                FileTarget::ClaudeCode,
                "skills/claude-code/iii-storage/examples/upload.md"
            )
            .as_deref(),
            Some("claude-skills/iii-storage/examples/upload.md")
        );
        assert_eq!(
            path_for_source(FileTarget::ClaudeCode, "skills/claude-code/stray.md"),
            None
        );
        assert_eq!(
            path_for_source(FileTarget::ClaudeCode, "skills/tickets/flow.md"),
            None
        );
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
        let targets = Targets {
            claude_code: TargetFolder {
                enabled: true,
                folder: Some("/home/demo/.claude/skills".into()),
                display: Some("~/.claude/skills".into()),
                detected: true,
                readers: vec!["Claude Code".into()],
            },
            ..Default::default()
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
        let (valid, issues) = skill_groups(files, &targets);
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

    /// A Claude Code skill folder.
    fn skill(name: impl Into<String>) -> SkillFolder {
        SkillFolder {
            target: FileTarget::ClaudeCode,
            name: name.into(),
        }
    }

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
                    format!("claude-skills/{folder}/SKILL.md"),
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
        lock.write_lock_file(path).unwrap();
        path.to_path_buf()
    }

    fn found(folder: &Path) -> Marker {
        match read_marker(folder) {
            MarkerRead::Found(m) => m,
            other => panic!("{other:?}"),
        }
    }

    const REGISTER: OwnerOp = OwnerOp::Register { take: false };

    /// A finished apply: registered before its files, confirmed after its
    /// `kits.lock`.
    fn install(root: &Path, name: &str, lock: &Path) {
        update_owners(root, &skill(name), KIT, lock, REGISTER).unwrap();
        update_owners(
            root,
            &skill(name),
            KIT,
            lock,
            OwnerOp::Confirm { registered: true },
        )
        .unwrap();
    }

    /// Each file with the sha256 it holds now, as a review sees it.
    fn reviewed(files: &[PathBuf]) -> Vec<(PathBuf, Option<String>)> {
        files
            .iter()
            .map(|f| {
                let sha = std::fs::read(f)
                    .ok()
                    .map(|b| super::super::lock::sha256_hex(&b));
                (f.clone(), sha)
            })
            .collect()
    }

    /// [`remove_files_if_unused`] for files as they are now.
    fn remove_now(
        root: &Path,
        lock: &Path,
        seen: Option<&FolderView>,
        files: &[PathBuf],
        known_use: &KnownUse,
    ) -> Result<Option<String>, MarkerFail> {
        let mut done = Removal::default();
        remove_files_if_unused(
            root,
            &skill("iii-storage"),
            KIT,
            lock,
            seen,
            &reviewed(files),
            known_use,
            &mut done,
        )
    }

    /// What a review told about the files deleted: each install path with
    /// the owners it said use it.
    fn told(entries: &[(&str, &[&Path])]) -> KnownUse {
        entries
            .iter()
            .map(|(path, owners)| {
                (
                    format!("claude-skills/iii-storage/{path}"),
                    owners.iter().map(|o| owner_key(o)).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn markers_track_live_owners_and_vanish_with_the_last() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let folder = root.join("iii-storage");
        let a = owner_lock(&tmp.path().join("a/kits.lock"), "iii-storage");
        let b = owner_lock(&tmp.path().join("b/kits.lock"), "iii-storage");
        update_owners(&root, &skill("iii-storage"), KIT, &a, REGISTER).unwrap();
        update_owners(&root, &skill("iii-storage"), KIT, &b, REGISTER).unwrap();
        update_owners(
            &root,
            &skill("iii-storage"),
            KIT,
            &b,
            OwnerOp::Confirm { registered: false },
        )
        .unwrap();
        let m = found(&folder);
        assert_eq!(m.kit, KIT);
        assert_eq!(m.owners, vec![owner_key(&a), owner_key(&b)]);
        // On unix the lock file is deleted while held; elsewhere it stays,
        // and the next operation (below) still takes the lock.
        #[cfg(unix)]
        assert!(
            !marker_lock_path(&folder).exists(),
            "the lock file goes away"
        );
        update_owners(&root, &skill("iii-storage"), KIT, &a, OwnerOp::Release).unwrap();
        assert_eq!(found(&folder).owners, vec![owner_key(&b)]);
        update_owners(&root, &skill("iii-storage"), KIT, &b, OwnerOp::Release).unwrap();
        assert_eq!(read_marker(&folder), MarkerRead::Missing);
        #[cfg(unix)]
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
            install(&root, "iii-storage", lock);
        }
        assert!(
            found(&folder).pending.is_empty(),
            "confirmed owners are settled"
        );
        // `moved` is gone, `other` records another folder, `broken` cannot be read.
        std::fs::remove_file(&moved).unwrap();
        std::fs::write(&broken, "version: [not a lock").unwrap();
        assert!(matches!(
            folder_owner(&root, &skill("iii-storage"), KIT, &a),
            FolderOwner::ThisKit { others } if others.len() == 1 && others[0].unknown()
        ));
        update_owners(&root, &skill("iii-storage"), KIT, &a, REGISTER).unwrap();
        assert_eq!(
            found(&folder).owners,
            vec![owner_key(&a), owner_key(&broken)]
        );
        // Releasing keeps the marker while an owner of unknown state is left.
        update_owners(&root, &skill("iii-storage"), KIT, &a, OwnerOp::Release).unwrap();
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
        let err = update_owners(&root, &skill("iii-storage"), KIT, &a, REGISTER).unwrap_err();
        assert!(
            matches!(&err, MarkerFail::Changed(m) if m.contains("acme/other")),
            "{err:?}"
        );
        // Another kit's marker is not this kit's to confirm or release…
        update_owners(&root, &skill("iii-storage"), KIT, &a, OwnerOp::Release).unwrap();
        assert_eq!(found(&folder).kit, "acme/other");
        assert!(
            update_owners(
                &root,
                &skill("iii-storage"),
                KIT,
                &a,
                OwnerOp::Confirm { registered: true }
            )
            .is_err()
        );
        // …until an overwrite was chosen.
        update_owners(
            &root,
            &skill("iii-storage"),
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
            update_owners(&root, &skill("iii-database"), KIT, &a, REGISTER),
            Err(MarkerFail::Changed(_))
        ));
        assert_eq!(read_marker(&other), MarkerRead::Missing);
        update_owners(
            &root,
            &skill("iii-database"),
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
                update_owners(&root, &skill("iii-storage"), KIT, &a, op),
                Err(MarkerFail::Changed(_))
            ));
        }
        update_owners(&root, &skill("iii-storage"), KIT, &a, OwnerOp::Release).unwrap();
        assert_eq!(
            std::fs::read_to_string(marker_path(&folder)).unwrap(),
            "{not json"
        );
        assert!(matches!(
            folder_owner(&root, &skill("iii-storage"), KIT, &a),
            FolderOwner::Unreadable(_)
        ));
    }

    #[test]
    fn a_held_marker_lock_is_busy_and_leaves_owners_unknown() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let folder = root.join("iii-storage");
        let a = owner_lock(&tmp.path().join("a/kits.lock"), "iii-storage");
        update_owners(&root, &skill("iii-storage"), KIT, &a, REGISTER).unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(marker_lock_path(&folder))
            .unwrap();
        held.lock().unwrap();
        assert!(matches!(
            update_owners(&root, &skill("iii-storage"), KIT, &a, OwnerOp::Release),
            Err(MarkerFail::Busy(_))
        ));
        assert!(matches!(
            folder_owner(&root, &skill("iii-storage"), KIT, &a),
            FolderOwner::Busy(r) if r.contains("another apply")
        ));
        assert_eq!(
            FolderView::of(&folder_owner(&root, &skill("iii-storage"), KIT, &a), KIT),
            None,
            "a busy folder is never planned for deletion"
        );
        held.unlock().unwrap();
        drop(held);
        update_owners(&root, &skill("iii-storage"), KIT, &a, OwnerOp::Release).unwrap();
        assert_eq!(read_marker(&folder), MarkerRead::Missing);
    }

    #[test]
    fn a_registered_owner_is_live_until_it_confirms_or_its_grace_ends() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let folder = root.join("iii-storage");
        let a = owner_lock(&tmp.path().join("a/kits.lock"), "iii-storage");
        install(&root, "iii-storage", &a);
        // `b` registered, but its apply has not written a kits.lock yet.
        let b = tmp.path().join("b/kits.lock");
        std::fs::create_dir_all(b.parent().unwrap()).unwrap();
        update_owners(&root, &skill("iii-storage"), KIT, &b, REGISTER).unwrap();
        assert!(found(&folder).pending.contains_key(&owner_key(&b)));
        let others = match folder_owner(&root, &skill("iii-storage"), KIT, &a) {
            FolderOwner::ThisKit { others } => others,
            other => panic!("{other:?}"),
        };
        assert_eq!(others.len(), 1);
        assert_eq!(others[0].why_unknown, Some(UnknownOwner::Installing));
        assert!(others[0].describe().contains("installing it right now"));
        // `a` releasing keeps `b`, and the marker.
        update_owners(&root, &skill("iii-storage"), KIT, &a, OwnerOp::Release).unwrap();
        assert_eq!(found(&folder).owners, vec![owner_key(&b)]);
        // A registration older than the grace period is judged by its lock.
        let mut m = found(&folder);
        m.pending.insert(owner_key(&b), 0);
        std::fs::write(marker_path(&folder), serde_json::to_vec(&m).unwrap()).unwrap();
        install(&root, "iii-storage", &a);
        assert_eq!(found(&folder).owners, vec![owner_key(&a)]);
        // Confirming settles the registration.
        update_owners(&root, &skill("iii-storage"), KIT, &b, REGISTER).unwrap();
        owner_lock(&b, "iii-storage");
        update_owners(
            &root,
            &skill("iii-storage"),
            KIT,
            &b,
            OwnerOp::Confirm { registered: true },
        )
        .unwrap();
        let m = found(&folder);
        assert_eq!(m.owners, vec![owner_key(&a), owner_key(&b)]);
        assert!(m.pending.is_empty(), "{m:?}");
    }

    #[test]
    fn an_owner_whose_project_cannot_be_reached_stays_live() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let folder = root.join("iii-storage");
        let a = owner_lock(&tmp.path().join("a/kits.lock"), "iii-storage");
        install(&root, "iii-storage", &a);
        // A project on a disk that is not mounted: its whole folder is absent.
        let unmounted = tmp.path().join("media/disk/project/kits.lock");
        let mut m = found(&folder);
        m.owners.push(owner_key(&unmounted));
        m.owners.push("relative/kits.lock".into());
        std::fs::write(marker_path(&folder), serde_json::to_vec(&m).unwrap()).unwrap();
        let others = match folder_owner(&root, &skill("iii-storage"), KIT, &a) {
            FolderOwner::ThisKit { others } => others,
            other => panic!("{other:?}"),
        };
        assert_eq!(others.len(), 2, "{others:?}");
        assert!(
            others
                .iter()
                .all(|o| o.why_unknown == Some(UnknownOwner::Unreachable))
        );
        update_owners(&root, &skill("iii-storage"), KIT, &a, OwnerOp::Release).unwrap();
        assert_eq!(found(&folder).owners.len(), 2, "never dropped as gone");
    }

    #[test]
    fn a_registration_is_put_back_as_it_was() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let a = owner_lock(&tmp.path().join("a/kits.lock"), "iii-storage");

        // Another kit's marker taken over by an overwrite comes back.
        let taken = root.join("iii-storage");
        std::fs::create_dir_all(&taken).unwrap();
        let theirs = r#"{"kit":"acme/other","owners":["/elsewhere/kits.lock"]}"#;
        std::fs::write(marker_path(&taken), theirs).unwrap();
        let reg = register_owner(&root, &skill("iii-storage"), KIT, &a, true).unwrap();
        assert_eq!(found(&taken).kit, KIT);
        undo_registration(&root, KIT, &a, &reg).unwrap();
        assert_eq!(found(&taken).kit, "acme/other");
        assert_eq!(
            found(&taken).owners,
            vec!["/elsewhere/kits.lock".to_string()]
        );

        // A folder the registration created goes away again.
        let reg = register_owner(&root, &skill("iii-database"), KIT, &a, false).unwrap();
        assert!(root.join("iii-database").is_dir());
        undo_registration(&root, KIT, &a, &reg).unwrap();
        assert!(!root.join("iii-database").exists());

        // A marker changed since: only this project's registration goes.
        let shared = root.join("iii-native-ui");
        let a = owner_lock(&tmp.path().join("a2/kits.lock"), "iii-native-ui");
        let b = owner_lock(&tmp.path().join("b2/kits.lock"), "iii-native-ui");
        install(&root, "iii-native-ui", &b);
        let reg = register_owner(&root, &skill("iii-native-ui"), KIT, &a, false).unwrap();
        let c = tmp.path().join("c/kits.lock");
        std::fs::create_dir_all(c.parent().unwrap()).unwrap();
        update_owners(&root, &skill("iii-native-ui"), KIT, &c, REGISTER).unwrap();
        undo_registration(&root, KIT, &a, &reg).unwrap();
        let m = found(&shared);
        assert_eq!(m.owners, vec![owner_key(&b), owner_key(&c)]);
        assert!(!m.pending.contains_key(&owner_key(&a)));

        // An owner already listed before stays listed.
        install(&root, "iii-native-ui", &a);
        let reg = register_owner(&root, &skill("iii-native-ui"), KIT, &a, false).unwrap();
        update_owners(&root, &skill("iii-native-ui"), KIT, &c, OwnerOp::Release).unwrap();
        undo_registration(&root, KIT, &a, &reg).unwrap();
        let m = found(&shared);
        assert!(m.owners.contains(&owner_key(&a)), "{m:?}");
        assert!(!m.pending.contains_key(&owner_key(&a)), "{m:?}");
    }

    #[test]
    fn deletions_wait_for_owners_the_plan_did_not_know() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let folder = root.join("iii-storage");
        let a = owner_lock(&tmp.path().join("a/kits.lock"), "iii-storage");
        install(&root, "iii-storage", &a);
        std::fs::create_dir_all(folder.join("examples")).unwrap();
        std::fs::write(folder.join("SKILL.md"), "kit").unwrap();
        std::fs::write(folder.join("examples/upload.md"), "kit").unwrap();
        let files = [folder.join("SKILL.md"), folder.join("examples/upload.md")];
        let seen = match folder_owner(&root, &skill("iii-storage"), KIT, &a) {
            owner @ FolderOwner::ThisKit { .. } => FolderView::of(&owner, KIT).unwrap(),
            other => panic!("{other:?}"),
        };
        assert!(seen.others.is_empty());

        // `b` registers after the plan: nothing is deleted.
        let b = tmp.path().join("b/kits.lock");
        std::fs::create_dir_all(b.parent().unwrap()).unwrap();
        update_owners(&root, &skill("iii-storage"), KIT, &b, REGISTER).unwrap();
        let nothing = told(&[("SKILL.md", &[]), ("examples/upload.md", &[])]);
        let why =
            check_removal(&root, &skill("iii-storage"), KIT, &a, Some(&seen), &nothing).unwrap();
        assert!(why.is_some_and(|w| w.contains("installing it right now")));
        let why = remove_now(&root, &a, Some(&seen), &files, &nothing)
            .unwrap()
            .unwrap();
        assert!(why.contains("also installed by"), "{why}");
        assert!(files.iter().all(|f| f.exists()));

        // An owner the review told about (the user chose remove anyway) does
        // not stop it.
        let seen_b =
            FolderView::of(&folder_owner(&root, &skill("iii-storage"), KIT, &a), KIT).unwrap();
        let told_b = told(&[("SKILL.md", &[&b]), ("examples/upload.md", &[&b])]);
        assert_eq!(
            remove_now(&root, &a, Some(&seen_b), &files, &told_b).unwrap(),
            None
        );
        assert!(files.iter().all(|f| !f.exists()));
        assert!(!folder.join("examples").exists(), "emptied folders go");
        assert!(folder.is_dir(), "the skill folder keeps its marker");

        // No record of the plan: only a folder nobody else uses.
        std::fs::write(folder.join("SKILL.md"), "kit").unwrap();
        assert!(
            check_removal(&root, &skill("iii-storage"), KIT, &a, None, &nothing)
                .unwrap()
                .is_some()
        );
        // A marker gone since the plan keeps the files.
        update_owners(&root, &skill("iii-storage"), KIT, &b, OwnerOp::Release).unwrap();
        std::fs::remove_file(marker_path(&folder)).unwrap();
        assert!(
            remove_now(&root, &a, Some(&seen), &files[..1], &nothing)
                .unwrap()
                .unwrap()
                .contains("marker is gone")
        );
        assert!(folder.join("SKILL.md").exists());
    }

    /// A file the plan found nobody else recording is not deleted once an
    /// owner the plan knew records it too (it installed that file since).
    #[test]
    fn a_known_owner_that_starts_recording_a_file_keeps_it() {
        use super::super::lock::LockedFile;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let folder = root.join("iii-storage");
        let a = owner_lock(&tmp.path().join("a/kits.lock"), "iii-storage");
        let b = owner_lock(&tmp.path().join("b/kits.lock"), "iii-storage");
        install(&root, "iii-storage", &a);
        install(&root, "iii-storage", &b);
        std::fs::create_dir_all(folder.join("examples")).unwrap();
        std::fs::write(folder.join("examples/upload.md"), "kit").unwrap();
        let files = [folder.join("examples/upload.md")];
        let unshared = told(&[("examples/upload.md", &[])]);
        let seen =
            FolderView::of(&folder_owner(&root, &skill("iii-storage"), KIT, &a), KIT).unwrap();
        assert!(seen.others.contains(&owner_key(&b)));

        // b records upload.md now.
        let mut lock = KitsLock::read_lock_file(&b).unwrap();
        lock.kits.get_mut(KIT).unwrap().files.insert(
            "claude-skills/iii-storage/examples/upload.md".to_string(),
            LockedFile {
                sha256: "1".repeat(64),
                skipped: false,
            },
        );
        lock.write_lock_file(&b).unwrap();
        let why = check_removal(
            &root,
            &skill("iii-storage"),
            KIT,
            &a,
            Some(&seen),
            &unshared,
        )
        .unwrap()
        .unwrap();
        assert!(why.contains("also installed by"), "{why}");
        let why = remove_now(&root, &a, Some(&seen), &files, &unshared)
            .unwrap()
            .unwrap();
        assert!(why.contains("also installed by"), "{why}");
        assert!(files[0].exists());

        // Without that record, the known owner does not keep it.
        let b = owner_lock(&b, "iii-storage");
        assert_eq!(
            remove_now(&root, &a, Some(&seen), &files, &unshared).unwrap(),
            None
        );
        assert!(!files[0].exists());
        assert!(found(&folder).owners.contains(&owner_key(&b)));
    }

    /// A file the review told was shared (b records it) and the user chose
    /// to remove anyway goes while only b records it; an owner the plan
    /// knew for the folder but not for that file (c) that records it by now
    /// keeps it.
    #[test]
    fn a_shared_file_removed_knowingly_waits_for_an_owner_the_review_did_not_name() {
        use super::super::lock::LockedFile;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let folder = root.join("iii-storage");
        let a = owner_lock(&tmp.path().join("a/kits.lock"), "iii-storage");
        let b = owner_lock(&tmp.path().join("b/kits.lock"), "iii-storage");
        let c = owner_lock(&tmp.path().join("c/kits.lock"), "iii-storage");
        for owner in [&a, &b, &c] {
            install(&root, "iii-storage", owner);
        }
        let upload = "claude-skills/iii-storage/examples/upload.md".to_string();
        let records_upload = |lock: &Path| {
            let mut kits = KitsLock::read_lock_file(lock).unwrap();
            kits.kits.get_mut(KIT).unwrap().files.insert(
                upload.clone(),
                LockedFile {
                    sha256: "1".repeat(64),
                    skipped: false,
                },
            );
            kits.write_lock_file(lock).unwrap();
        };
        records_upload(&b);
        std::fs::create_dir_all(folder.join("examples")).unwrap();
        std::fs::write(folder.join("examples/upload.md"), "kit").unwrap();
        let files = [folder.join("examples/upload.md")];
        let seen =
            FolderView::of(&folder_owner(&root, &skill("iii-storage"), KIT, &a), KIT).unwrap();
        assert!(seen.others.contains(&owner_key(&c)));
        let told_b = told(&[("examples/upload.md", &[&b])]);

        // c records it too now.
        records_upload(&c);
        let why = check_removal(&root, &skill("iii-storage"), KIT, &a, Some(&seen), &told_b)
            .unwrap()
            .unwrap();
        assert!(why.contains("also installed by"), "{why}");
        assert!(why.contains(&display_path(c.parent().unwrap())), "{why}");
        assert!(
            remove_now(&root, &a, Some(&seen), &files, &told_b)
                .unwrap()
                .is_some()
        );
        assert!(files[0].exists());

        // Without c's record, b's (told) does not keep it.
        let _ = owner_lock(&c, "iii-storage");
        assert_eq!(
            remove_now(&root, &a, Some(&seen), &files, &told_b).unwrap(),
            None
        );
        assert!(!files[0].exists());
    }

    /// A project the plan knew whose apply is under way (registered, its
    /// files written, its `kits.lock` not yet) may be writing any file of
    /// the folder: its old lock never proves one unused. Once it confirms,
    /// its lock says again.
    #[test]
    fn a_known_owner_between_its_file_writes_and_its_lock_keeps_the_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let folder = root.join("iii-storage");
        let a = owner_lock(&tmp.path().join("a/kits.lock"), "iii-storage");
        let b = owner_lock(&tmp.path().join("b/kits.lock"), "iii-storage");
        install(&root, "iii-storage", &a);
        install(&root, "iii-storage", &b);
        std::fs::create_dir_all(folder.join("examples")).unwrap();
        std::fs::write(folder.join("examples/upload.md"), "kit").unwrap();
        let files = [folder.join("examples/upload.md")];
        let unshared = told(&[("examples/upload.md", &[])]);
        let seen =
            FolderView::of(&folder_owner(&root, &skill("iii-storage"), KIT, &a), KIT).unwrap();
        assert!(seen.others.contains(&owner_key(&b)));

        // b's update: registered, then upload.md written; its kits.lock
        // still has only SKILL.md.
        update_owners(&root, &skill("iii-storage"), KIT, &b, REGISTER).unwrap();
        write_file(&root, &files[0], b"kit").unwrap();
        let others = match folder_owner(&root, &skill("iii-storage"), KIT, &a) {
            FolderOwner::ThisKit { others } => others,
            other => panic!("{other:?}"),
        };
        assert!(others[0].installing && !others[0].unknown(), "{others:?}");
        let why = check_removal(
            &root,
            &skill("iii-storage"),
            KIT,
            &a,
            Some(&seen),
            &unshared,
        )
        .unwrap()
        .unwrap();
        assert!(why.contains("installing it right now"), "{why}");
        let why = remove_now(&root, &a, Some(&seen), &files, &unshared)
            .unwrap()
            .unwrap();
        assert!(why.contains("installing it right now"), "{why}");
        assert!(files[0].exists());

        // b confirms with a lock that does not record upload.md: it goes.
        update_owners(
            &root,
            &skill("iii-storage"),
            KIT,
            &b,
            OwnerOp::Confirm { registered: true },
        )
        .unwrap();
        assert_eq!(
            remove_now(&root, &a, Some(&seen), &files, &unshared).unwrap(),
            None
        );
        assert!(!files[0].exists());
    }

    /// Each file is read again right before it is deleted: one edited since
    /// the review stays, the rest go.
    #[test]
    fn a_file_edited_after_the_review_is_not_deleted() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let folder = root.join("iii-storage");
        let a = owner_lock(&tmp.path().join("a/kits.lock"), "iii-storage");
        install(&root, "iii-storage", &a);
        std::fs::write(folder.join("SKILL.md"), "kit").unwrap();
        std::fs::write(folder.join("reference.md"), "kit").unwrap();
        let files = [folder.join("SKILL.md"), folder.join("reference.md")];
        let review = reviewed(&files);
        let seen =
            FolderView::of(&folder_owner(&root, &skill("iii-storage"), KIT, &a), KIT).unwrap();
        std::fs::write(folder.join("reference.md"), "edited after the review").unwrap();
        let mut done = Removal::default();
        let why = remove_files_if_unused(
            &root,
            &skill("iii-storage"),
            KIT,
            &a,
            Some(&seen),
            &review,
            &KnownUse::new(),
            &mut done,
        )
        .unwrap();
        assert_eq!(why, None);
        assert_eq!(
            done,
            Removal {
                removed: vec![files[0].clone()],
                changed: vec![(
                    files[1].clone(),
                    super::super::lock::sha256_hex(b"edited after the review")
                )],
            }
        );
        assert!(!files[0].exists());
        assert_eq!(
            std::fs::read_to_string(&files[1]).unwrap(),
            "edited after the review"
        );
    }

    /// A deletion that fails part-way still reports the files already gone,
    /// so the apply can journal them.
    #[cfg(unix)]
    #[test]
    fn a_failed_deletion_reports_what_is_already_gone() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let folder = root.join("iii-storage");
        let a = owner_lock(&tmp.path().join("a/kits.lock"), "iii-storage");
        install(&root, "iii-storage", &a);
        std::fs::create_dir_all(folder.join("examples")).unwrap();
        std::fs::write(folder.join("SKILL.md"), "kit").unwrap();
        std::fs::write(folder.join("examples/upload.md"), "kit").unwrap();
        let files = [folder.join("SKILL.md"), folder.join("examples/upload.md")];
        let review = reviewed(&files);
        let seen =
            FolderView::of(&folder_owner(&root, &skill("iii-storage"), KIT, &a), KIT).unwrap();
        let examples = folder.join("examples");
        std::fs::set_permissions(&examples, std::fs::Permissions::from_mode(0o555)).unwrap();
        let writable = std::fs::write(examples.join("probe"), "").is_ok();
        let mut done = Removal::default();
        let out = remove_files_if_unused(
            &root,
            &skill("iii-storage"),
            KIT,
            &a,
            Some(&seen),
            &review,
            &KnownUse::new(),
            &mut done,
        );
        std::fs::set_permissions(&examples, std::fs::Permissions::from_mode(0o755)).unwrap();
        if writable {
            return; // Running as root: permissions cannot make it fail.
        }
        assert!(matches!(out, Err(MarkerFail::Io(_))), "{out:?}");
        assert_eq!(done.removed, vec![files[0].clone()]);
        assert!(done.changed.is_empty());
        assert!(files[1].exists());
    }

    /// Creating a file that must not exist never replaces one that appeared:
    /// without hard links, a rename that never replaces; without that
    /// either (the system or the file system offers none), the write fails
    /// and writes nothing. The rename's outcomes are injected, so the test
    /// does not depend on what the temp file system supports; the real one
    /// is held to the same promise, whichever outcome it has here.
    #[test]
    fn a_new_file_is_never_created_over_one_that_appeared() {
        use std::io::{Error, ErrorKind};
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let dest = root.join("iii-storage/SKILL.md");
        let no_links =
            |_: &Path, _: &Path| -> std::io::Result<()> { Err(Error::other("no hard links here")) };
        // A rename that never replaces, as renameat2(RENAME_NOREPLACE) does.
        let exclusive = |from: &Path, to: &Path| -> std::io::Result<()> {
            if to.exists() {
                return Err(Error::from(ErrorKind::AlreadyExists));
            }
            std::fs::rename(from, to)
        };
        // A file system (or system) without one.
        let unsupported = |_: &Path, _: &Path| -> std::io::Result<()> {
            Err(Error::new(ErrorKind::Unsupported, "not supported here"))
        };
        let staged = |bytes: &[u8]| stage(&root, &dest, bytes).unwrap();
        let leftovers = || {
            std::fs::read_dir(dest.parent().unwrap())
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|n| crate::sources::is_staging_name(n))
                .count()
        };
        let content = || std::fs::read_to_string(&dest).unwrap();

        // Absent: created.
        assert_eq!(
            publish_new(&staged(b"kit"), &dest, no_links, exclusive),
            Ok(true)
        );
        assert_eq!(content(), "kit");
        assert_eq!(leftovers(), 0);
        // Someone created it meanwhile: left alone.
        std::fs::write(&dest, "theirs").unwrap();
        assert_eq!(
            publish_new(&staged(b"kit again"), &dest, no_links, exclusive),
            Ok(false)
        );
        assert_eq!(content(), "theirs");
        assert_eq!(leftovers(), 0);
        // No rename that never replaces: fails, writing nothing.
        let failed = publish_new(&staged(b"kit"), &dest, no_links, unsupported);
        assert!(failed.is_err(), "{failed:?}");
        assert_eq!(content(), "theirs");
        assert_eq!(leftovers(), 0);
        std::fs::remove_file(&dest).unwrap();
        let failed = publish_new(&staged(b"kit"), &dest, no_links, unsupported);
        assert!(failed.is_err(), "{failed:?}");
        assert!(!dest.exists());
        assert_eq!(leftovers(), 0);

        // The real rename, whether this file system supports it or not:
        // created, or failed with nothing written; never over a file.
        match publish_new(&staged(b"kit"), &dest, no_links, rename_no_replace) {
            Ok(true) => assert_eq!(content(), "kit"),
            Err(_) => assert!(!dest.exists()),
            Ok(false) => panic!("nothing was there to keep"),
        }
        std::fs::write(&dest, "theirs").unwrap();
        let kept = publish_new(&staged(b"kit"), &dest, no_links, rename_no_replace);
        assert!(kept != Ok(true), "{kept:?}");
        assert_eq!(content(), "theirs");
        assert_eq!(leftovers(), 0);
    }

    /// A conditional replace writes only over what the caller judged.
    #[test]
    fn a_replace_never_overwrites_a_file_that_changed_since_it_was_read() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let dest = root.join("iii-storage/SKILL.md");
        // Expected absent, but someone created it.
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, "theirs").unwrap();
        assert!(!replace_file(&root, &dest, b"kit", None).unwrap());
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "theirs");
        // Expected the old bytes, but they were edited.
        let old = super::super::lock::sha256_hex(b"old");
        assert!(!replace_file(&root, &dest, b"kit", Some(&old)).unwrap());
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "theirs");
        // What the caller judged: replaced.
        let theirs = super::super::lock::sha256_hex(b"theirs");
        assert!(replace_file(&root, &dest, b"kit", Some(&theirs)).unwrap());
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "kit");
        // Absent as expected: created.
        let other = root.join("iii-storage/reference.md");
        assert!(replace_file(&root, &other, b"ref", None).unwrap());
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "ref");
        // No staging file is left behind.
        let names: Vec<_> = std::fs::read_dir(dest.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().all(|n| !crate::sources::is_staging_name(n)),
            "{names:?}"
        );
    }

    /// A reviewed takeover replaces only the owner it was reviewed against.
    #[test]
    fn a_takeover_holds_only_for_the_owner_the_review_saw() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let folder = root.join("iii-storage");
        let a = tmp.path().join("a/kits.lock");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("SKILL.md"), "theirs").unwrap();
        std::fs::write(
            marker_path(&folder),
            r#"{"kit":"acme/third","owners":["/nowhere/kits.lock"]}"#,
        )
        .unwrap();
        let err = register_taking(
            &root,
            &skill("iii-storage"),
            KIT,
            &a,
            Takeover::Reviewed(Some("acme/other")),
        )
        .unwrap_err();
        assert!(
            matches!(&err, MarkerFail::Changed(m) if m.contains("acme/third")),
            "{err:?}"
        );
        assert_eq!(found(&folder).kit, "acme/third");
        let err = register_taking(
            &root,
            &skill("iii-storage"),
            KIT,
            &a,
            Takeover::Reviewed(None),
        )
        .unwrap_err();
        assert!(matches!(err, MarkerFail::Changed(_)));
        register_taking(
            &root,
            &skill("iii-storage"),
            KIT,
            &a,
            Takeover::Reviewed(Some("acme/third")),
        )
        .unwrap();
        assert_eq!(found(&folder).kit, KIT);
        // A marker that went away since the review: the reviewed files are taken.
        let folder = root.join("iii-database");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("SKILL.md"), "theirs").unwrap();
        register_taking(
            &root,
            &skill("iii-database"),
            KIT,
            &a,
            Takeover::Reviewed(Some("acme/other")),
        )
        .unwrap();
        assert_eq!(found(&folder).kit, KIT);
    }

    #[test]
    fn leftover_staging_files_leave_a_folder_free() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("iii-storage");
        std::fs::create_dir_all(folder.join("examples")).unwrap();
        std::fs::write(marker_path(&folder), "{}").unwrap();
        std::fs::write(
            folder.join(crate::sources::staging_name("SKILL.md")),
            "half",
        )
        .unwrap();
        std::fs::write(
            folder
                .join("examples")
                .join(crate::sources::staging_name("upload.md")),
            "half",
        )
        .unwrap();
        assert!(folder_is_free(&folder));
        std::fs::write(folder.join("examples/notes.md"), "mine").unwrap();
        assert!(!folder_is_free(&folder));
        std::fs::remove_file(folder.join("examples/notes.md")).unwrap();
        std::fs::write(folder.join("SKILL.md.tmp"), "mine").unwrap();
        assert!(!folder_is_free(&folder), "only this worker's staging names");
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
            assert_eq!(SkillFolder::of(bad), None, "{bad}");
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        assert!(check_below_root(&root, &root.join("../x.md")).is_err());
        assert!(
            check_below_root(&root, &root.join("a/./b.md")).is_ok(),
            "`.` is dropped by join"
        );
        assert!(check_below_root(&root, &root.join("a/../../b.md")).is_err());
        assert!(
            update_owners(
                &root,
                &skill(".."),
                KIT,
                &tmp.path().join("kits.lock"),
                REGISTER
            )
            .is_err()
        );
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
    #[should_panic(expected = "a real agent folder")]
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
