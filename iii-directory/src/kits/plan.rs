//! Kit plans — the contract between `directory::download-kit` /
//! `plan-update` / `remove`, `directory::kits::apply`, the Kits page and the
//! chat cards.
//!
//! A plan says, before anything is written, what an install, update or
//! removal would do to this project: every file with its change and local
//! state, every collision with a file someone else owns, the three-way
//! merge of files the user edited, the workers Compose would add or move,
//! the capabilities the kit's profiles gain, and what blocks the apply.
//! File bodies are not part of the plan itself: they ride in
//! [`PlanContents`], stored next to it and served by `directory::kits::plan`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::claude::{self, FolderOwner, SkillFolder, TargetFolder, Targets};
use super::compose::{DeclaredWorker, declared_workers};
use super::kitref::{bump_kind, is_major_jump, satisfies};
use super::lock::{FileState, KitsLock, LockedKit, local_sha, sha256_hex};
use super::merge::{MergeStatus, three_way};
use super::origin::{OriginIndex, SourceKind};
use super::paths::{
    agent_id_for_path, install_path_for_source, skill_id_for_source, source_for_install_path,
};
use super::registry::{
    AgentEntry, Author, Capabilities, Deprecation, FunctionAdded, KitDetail, KitFunction,
    KitRegistry, ModelChanged, SkillEntry,
};
use crate::config::SkillsConfig;

/// How long a pending plan stays valid.
pub const PLAN_TTL_HOURS: i64 = 24;

/// Profiles bundled with the worker (`crate::bundled`).
pub const BUILTIN_AGENTS: [&str; 3] = ["default", "iii", "iii-minimal"];

/// Where kit operations read and write — resolved once from the config so
/// tests can point everything at a temporary directory.
#[derive(Debug, Clone)]
pub struct KitsEnv {
    pub agents_folder: PathBuf,
    /// Lower-precedence agent roots (`~/.iii/agents`).
    pub global_agent_roots: Vec<PathBuf>,
    pub skills_folder: PathBuf,
    /// Where Claude Code skills install; `None` when the target is off
    /// (disabled, or Claude Code is not on this machine).
    pub claude_skills_folder: Option<PathBuf>,
    /// Where the skills of the other coding agents install; `None` when the
    /// target is off (disabled, no agent that reads it on this machine, or
    /// the same folder as Claude Code's).
    pub agents_skills_folder: Option<PathBuf>,
    /// The agents found on this machine that read `agents_skills_folder`.
    pub agents_readers: Vec<String>,
    pub lock_path: PathBuf,
    pub compose_file: PathBuf,
    pub plans_dir: PathBuf,
    pub updates_cache: PathBuf,
    pub registry_base: String,
    pub registry_web: Option<String>,
    /// Count downloads as CI (`CI` is set in the environment).
    pub ci: bool,
}

/// The coding agents' skills folders kits install into, from the config and
/// from what is on the machine whose home is `home`: Claude Code's, the one
/// the other agents share, and who of those reads it.
///
/// A default folder is used only when an agent that reads it was found: an
/// agent that is not here gets no copies. A folder the operator set
/// themselves is always used. One folder under both names is Claude Code's.
fn agent_folders(
    cfg: &SkillsConfig,
    home: Option<&Path>,
) -> (Option<PathBuf>, Option<PathBuf>, Vec<String>) {
    let is_default =
        |folder: &Path, default: &str| home.is_some_and(|home| folder == home.join(default));
    let claude = cfg.resolved_claude_skills_folder().filter(|folder| {
        !is_default(folder, ".claude/skills") || home.is_some_and(claude::claude_code_found)
    });
    let found = home.and_then(claude::agents_found);
    let agents = cfg
        .resolved_kit_agents_skills_folder()
        .filter(|folder| !is_default(folder, ".agents/skills") || found.is_some())
        .filter(|folder| {
            !claude
                .as_deref()
                .is_some_and(|claude| claude::same_folder(claude, folder))
        });
    let readers = agents
        .is_some()
        .then_some(found)
        .flatten()
        .unwrap_or_default();
    (claude, agents, readers)
}

impl KitsEnv {
    pub fn from_config(cfg: &SkillsConfig) -> Self {
        let roots = cfg.resolved_agents_roots();
        let (claude_skills_folder, agents_skills_folder, agents_readers) =
            agent_folders(cfg, dirs::home_dir().as_deref());
        // Unit tests never get the real `~/.claude` or `~/.agents`: one that
        // does not set its own folders runs with those targets off.
        let own = |folder: Option<PathBuf>| {
            folder.filter(|f| !cfg!(test) || !claude::is_in_real_agent_home(f))
        };
        Self {
            agents_folder: cfg.resolved_agents_folder(),
            global_agent_roots: roots.into_iter().skip(1).collect(),
            skills_folder: cfg.resolved_skills_folder(),
            claude_skills_folder: own(claude_skills_folder),
            agents_skills_folder: own(agents_skills_folder),
            agents_readers,
            lock_path: super::paths::kits_lock(),
            compose_file: super::paths::compose_file(),
            plans_dir: super::paths::plans_dir(),
            updates_cache: super::paths::updates_cache(),
            registry_base: cfg.registry_base().to_string(),
            registry_web: cfg.registry_web_url.clone(),
            ci: std::env::var_os("CI").is_some_and(|v| !v.is_empty() && v != "false" && v != "0"),
        }
    }

    /// Absolute file behind a logical install path.
    pub fn abs(&self, install_path: &str) -> Option<PathBuf> {
        match super::paths::classify_install_path(install_path)? {
            super::paths::InstallTarget::Agent { id } => {
                Some(self.agents_folder.join(format!("{id}.md")))
            }
            super::paths::InstallTarget::Skill { rest } => Some(self.skills_folder.join(rest)),
            super::paths::InstallTarget::Native { target, name, rest } => {
                Some(self.target_root(target)?.join(name).join(rest))
            }
        }
    }

    /// The root a logical install path lives under (where pruning stops).
    pub fn root_of(&self, install_path: &str) -> Option<&Path> {
        if let Some(target) = FileTarget::of(install_path) {
            self.target_root(target)
        } else if install_path.starts_with("agents/") {
            Some(&self.agents_folder)
        } else {
            Some(&self.skills_folder)
        }
    }

    /// The folder a target's skills install into; `None` when it is off.
    pub fn target_root(&self, target: FileTarget) -> Option<&Path> {
        match target {
            FileTarget::ClaudeCode => self.claude_skills_folder.as_deref(),
            FileTarget::AgentsSkills => self.agents_skills_folder.as_deref(),
        }
    }

    pub fn read_lock(&self) -> Result<KitsLock, String> {
        KitsLock::read(&self.lock_path)
    }

    pub fn kit_web_url(&self, kit: &str) -> String {
        super::registry::kit_web_url(&self.registry_base, self.registry_web.as_deref(), kit)
    }

    pub fn worker_web_url(&self, worker: &str) -> String {
        super::registry::worker_web_url(&self.registry_base, self.registry_web.as_deref(), worker)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlanKind {
    Install,
    Update,
    Remove,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Agent,
    Skill,
}

/// Where a file installs besides the project: a coding agent's skills folder.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum FileTarget {
    /// A native Claude Code skill (`claude-skills/<name>/…`).
    ClaudeCode,
    /// The copy the other coding agents read (`agents-skills/<name>/…`,
    /// under `~/.agents/skills`).
    AgentsSkills,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Added,
    Modified,
    Removed,
    /// The lock keeps the user's choice to skip this file; the kit's
    /// version changed and is offered again.
    Kept,
}

/// What the file is on disk right now, relative to the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LocalState {
    /// Nothing at the path.
    Absent,
    /// Matches the kit's base (or, on install, the kit's content).
    Intact,
    /// Differs from the base the kit installed.
    Edited,
    /// The lock lists it but the file was deleted.
    Missing,
    /// Someone else's file sits at the path.
    Occupied,
}

/// A per-file choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// Write the kit's file over what is there.
    Overwrite,
    /// Keep what is there; the lock marks the kit's file `skipped`.
    Keep,
    /// Take the kit's new version (drops local edits).
    Kit,
    /// Keep the local file as it is.
    Mine,
    /// Write the merge result (the plan's, or `content` from the caller).
    Merged,
    /// Delete the file.
    Remove,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Collision {
    /// Who owns the file at the path today.
    pub owner: SourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// sha256 of the file there now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// The owner's copy was edited locally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<bool>,
    /// The other project (absolute folder) that installed a shared Claude
    /// Code skill folder through the same kit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
}

/// Changed frontmatter of a profile between two kit versions.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentChanges {
    /// Scalar fields that changed: `field → [from, to]`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, (Option<String>, Option<String>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub functions_added: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub functions_removed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills_added: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills_removed: Vec<String>,
}

impl AgentChanges {
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
            && self.functions_added.is_empty()
            && self.functions_removed.is_empty()
            && self.skills_added.is_empty()
            && self.skills_removed.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlanFile {
    /// Logical install path (`agents/<id>.md`, `skills/<handle>/<kit>/…`).
    pub path: String,
    /// Path inside the kit (`agents/<id>.md`, `skills/…`).
    pub source: String,
    pub kind: FileKind,
    /// `claude_code` for a Claude Code skill's file, `agents_skills` for the
    /// copy the other coding agents read; absent for the project's files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<FileTarget>,
    /// The Claude Code skill (folder name) the file belongs to; only with
    /// `target: claude_code`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_skill: Option<String>,
    /// Agent profile id, or skill id (a coding agent's file: `<name>` for its
    /// `SKILL.md`, `<name>/<rest>` otherwise).
    pub id: String,
    pub change: Change,
    pub local: LocalState,
    /// Content hash the kit installed (the merge base).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// Content hash of the kit's version this plan installs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theirs: Option<String>,
    /// Content hash of the local file when the plan was made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ours: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collision: Option<Collision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge: Option<MergeStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflicts: Option<usize>,
    /// Applied when the caller decides nothing; `null` = a decision is required.
    pub default: Option<Decision>,
    /// Choices the apply accepts for this file.
    pub options: Vec<Decision>,
    /// The lock says the user kept someone else's file here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skipped: bool,
    /// One-line explanation for the review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Kit profile frontmatter (agents; the side this plan installs, or the
    /// removed one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentEntry>,
    /// Frontmatter changes versus the installed version (modified agents).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_changes: Option<AgentChanges>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_changed: Option<bool>,
    /// Skill frontmatter (skills).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill: Option<SkillEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkerAction {
    /// Not in the compose file: `compose::add` declares it with the kit's range.
    Add,
    /// Declared, but the installed version is outside the kit's range:
    /// `compose::add` re-declares the range and Compose moves the worker.
    Update,
    /// The range changed and the compose file still declares the kit's old
    /// range; the installed version already satisfies the new one, so only
    /// the declaration moves.
    Redeclare,
    None,
    /// The kit no longer declares it. Never removed unless asked
    /// (`remove_workers`).
    Remove,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlanWorker {
    pub name: String,
    /// Range the kit declares (absent for a worker the kit dropped).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
    /// Range the installed kit version declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range_from: Option<String>,
    /// Version Compose has installed.
    pub installed: Option<String>,
    /// `version:` selector in the compose file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    pub action: WorkerAction,
    /// Version the range resolves to in the registry today.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// Worker type (`binary`, `image`, …).
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "type")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The operator's `path://` build; kits never manage it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub path: bool,
    /// Other installed kits that declare this worker.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub used_by: Vec<String>,
    pub registry_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Issue {
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PlanCounts {
    pub agents: usize,
    /// iii skill files (the coding agents' copies are counted apart, in
    /// `claude_files` and `agents_skills_files`).
    pub skills: usize,
    /// Claude Code skill folders.
    #[serde(default)]
    pub claude_skills: usize,
    /// Claude Code skill files.
    #[serde(default)]
    pub claude_files: usize,
    /// Skill folders the other coding agents read (`~/.agents/skills`).
    #[serde(default)]
    pub agents_skills: usize,
    /// Files of those folders.
    #[serde(default)]
    pub agents_skills_files: usize,
    pub workers: usize,
    pub functions: usize,
    pub added: usize,
    pub modified: usize,
    pub removed: usize,
    pub unchanged: usize,
    pub collisions: usize,
    pub conflicts: usize,
    /// Files whose `default` is `null`.
    pub decisions_required: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Plan {
    pub plan_id: String,
    pub kind: PlanKind,
    pub kit: String,
    /// Installed version (update, remove).
    pub from: Option<String>,
    /// Version this plan installs (install, update).
    pub to: Option<String>,
    /// What was asked for (tag, version or range) — stored in the lock.
    pub requested: String,
    /// `major` | `minor` | `patch` | `prerelease` (update).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bump: Option<String>,
    pub major: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<Author>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    /// The kit's page in the registry web app.
    pub registry_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deprecation: Option<Deprecation>,
    pub workers: Vec<PlanWorker>,
    pub files: Vec<PlanFile>,
    pub capabilities: Capabilities,
    /// Functions the kit's profiles preload, with the worker that provides each.
    pub functions: Vec<KitFunction>,
    pub warnings: Vec<Issue>,
    pub blocking: Vec<Issue>,
    pub counts: PlanCounts,
    /// The Claude Code target when the plan was made.
    #[serde(default)]
    pub claude_code: TargetFolder,
    /// The folder the other coding agents read, when the plan was made.
    #[serde(default)]
    pub agents_skills: TargetFolder,
    pub created_at: String,
    pub expires_at: String,
    /// Where a human reviews it.
    pub review: String,
}

impl Plan {
    /// The coding agents' folders when the plan was made.
    pub fn targets(&self) -> Targets {
        Targets {
            claude_code: self.claude_code.clone(),
            agents_skills: self.agents_skills.clone(),
        }
    }
}

/// File bodies a plan refers to, stored beside it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlanContents {
    /// Kit blobs by sha256 (theirs and bases).
    #[serde(default)]
    pub blobs: BTreeMap<String, String>,
    /// Local file bodies when the plan was made, by install path.
    #[serde(default)]
    pub ours: BTreeMap<String, String>,
    /// Three-way merge results, by install path.
    #[serde(default)]
    pub merged: BTreeMap<String, String>,
    /// Who used each skill folder of a coding agent the plan deletes from
    /// (by [`SkillFolder::prefix`]), when it was made: the apply deletes only
    /// if nobody else started to since.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub claude_owners: BTreeMap<String, claude::FolderView>,
}

pub fn new_plan_id() -> String {
    format!("kp_{}", uuid::Uuid::new_v4().simple())
}

fn now_rfc3339(now: chrono::DateTime<chrono::Utc>) -> String {
    now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub const REVIEW_HINT: &str = "Review it in the ADE (Agents & Skills → Kits) or apply it with \
     `iii call directory::kits::apply plan_id=<plan_id>`.";

/// Everything a plan builder reads besides the registry.
pub struct LocalView<'a> {
    pub env: &'a KitsEnv,
    pub lock: &'a KitsLock,
    pub origins: OriginIndex,
    pub declared: BTreeMap<String, DeclaredWorker>,
    /// `compose::status` answered.
    pub compose_available: bool,
    /// The coding agents' folders.
    pub targets: Targets,
    /// A skill folder's marker another apply was changing while
    /// this plan was made: the plan is made again in a moment.
    busy: std::sync::Mutex<Option<String>>,
}

impl<'a> LocalView<'a> {
    pub fn load(env: &'a KitsEnv, lock: &'a KitsLock, compose_available: bool) -> Self {
        Self {
            env,
            lock,
            origins: OriginIndex::load(lock.clone(), &env.skills_folder),
            declared: declared_workers(&env.compose_file),
            compose_available,
            targets: Targets::of(env),
            busy: std::sync::Mutex::new(None),
        }
    }

    /// Who owns a coding agent's skill folder. A marker another apply is
    /// changing right now is remembered: the plan built with it is made
    /// again (see [`retry_while_busy`]), never kept.
    fn claude_owner(&self, root: &Path, skill: &SkillFolder, kit: &str) -> FolderOwner {
        let owner = claude::folder_owner(root, skill, kit, &self.env.lock_path);
        if let FolderOwner::Busy(reason) = &owner {
            let mut busy = self.busy.lock().unwrap_or_else(|p| p.into_inner());
            busy.get_or_insert_with(|| reason.clone());
        }
        owner
    }

    fn take_busy(&self) -> Option<String> {
        self.busy.lock().unwrap_or_else(|p| p.into_inner()).take()
    }

    fn read(&self, install_path: &str) -> Option<String> {
        self.env
            .abs(install_path)
            .and_then(|p| std::fs::read_to_string(p).ok())
    }
}

/// The kit's files at one version: install path → (source, sha, content).
pub(crate) type FileIndex = BTreeMap<String, (String, String, String)>;

/// The kit's files at one version, as a [`FileIndex`].
/// Each valid skill folder under `skills/claude-code/` appears once at its
/// iii skill path and once more per coding agents' target that is on
/// (`claude-skills/<name>/…`, `agents-skills/<name>/…`). The issues are
/// `claude_skill_invalid` warnings.
pub(crate) fn index_files(
    kit: &str,
    files: &super::registry::KitFiles,
    targets: &Targets,
) -> (FileIndex, Vec<Issue>) {
    let mut out = FileIndex::new();
    for file in &files.files {
        let Some(path) = install_path_for_source(kit, &file.path) else {
            continue;
        };
        if super::paths::classify_install_path(&path).is_none() {
            continue;
        }
        let sha = sha256_hex(file.content.as_bytes());
        out.insert(path, (file.path.clone(), sha, file.content.clone()));
    }
    if targets.on().next().is_none() {
        return (out, Vec::new());
    }
    let (valid, issues) = claude::skill_groups(
        files
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.content.as_str())),
        targets,
    );
    for file in &files.files {
        for target in targets.on() {
            let Some(path) = claude::path_for_source(target, &file.path) else {
                continue;
            };
            if !SkillFolder::of(&path).is_some_and(|skill| valid.contains(&skill.name))
                || super::paths::classify_install_path(&path).is_none()
            {
                continue;
            }
            let sha = sha256_hex(file.content.as_bytes());
            out.insert(path, (file.path.clone(), sha, file.content.clone()));
        }
    }
    (out, issues)
}

fn kind_of(path: &str) -> FileKind {
    if path.starts_with("agents/") {
        FileKind::Agent
    } else {
        FileKind::Skill
    }
}

fn id_of(kit: &str, path: &str, source: &str) -> String {
    agent_id_for_path(path)
        .or_else(|| claude::id_for_path(path))
        .or_else(|| skill_id_for_source(kit, source))
        .unwrap_or_else(|| path.to_string())
}

fn agent_entry(detail: &KitDetail, source: &str) -> Option<AgentEntry> {
    detail.agents.iter().find(|a| a.path == source).cloned()
}

fn skill_entry(detail: &KitDetail, source: &str) -> Option<SkillEntry> {
    detail.skills.iter().find(|s| s.path == source).cloned()
}

/// May anything be at `path`, readable or not? Only a sure "no such file"
/// says there is not (a folder that cannot be searched does not).
fn exists(path: &Path) -> bool {
    !matches!(path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// Who already owns a path the kit wants to write (install, or a file an
/// update adds). `None` when the path is free or holds identical content.
fn collision_for(
    view: &LocalView<'_>,
    kit: &str,
    path: &str,
    theirs_sha: &str,
) -> (LocalState, Option<String>, Option<Collision>) {
    let abs = view.env.abs(path);
    let local = abs.as_deref().and_then(local_sha);
    if let Some(sha) = &local {
        if sha == theirs_sha {
            return (LocalState::Intact, local, None);
        }
        let collision = match agent_id_for_path(path) {
            Some(id) => {
                let source = view
                    .origins
                    .classify_project_agent(&id, abs.as_deref().unwrap_or(Path::new("")));
                match source.kind {
                    // The kit owns it already (a reinstall without a lock entry).
                    SourceKind::Kit if source.kit.as_deref() == Some(kit) => None,
                    _ => Some(Collision {
                        owner: source.kind,
                        kit: source.kit,
                        worker: source.worker,
                        version: source.version,
                        sha256: local.clone(),
                        modified: source.modified,
                        project: None,
                    }),
                }
            }
            None => Some(Collision {
                owner: SourceKind::Local,
                kit: None,
                worker: None,
                version: None,
                sha256: local.clone(),
                modified: None,
                project: None,
            }),
        };
        return (LocalState::Occupied, local, collision);
    }
    // Something is there that cannot be read (no permission, a folder, a
    // broken link): not free.
    if abs.as_deref().is_some_and(exists) {
        let collision = Collision {
            owner: SourceKind::Local,
            kit: None,
            worker: None,
            version: None,
            sha256: None,
            modified: None,
            project: None,
        };
        return (LocalState::Occupied, None, Some(collision));
    }
    // Nothing in the project root: an agent id may still exist globally or
    // be bundled with the worker, and the project copy would shadow it.
    if let Some(id) = agent_id_for_path(path) {
        for root in &view.env.global_agent_roots {
            let global = root.join(format!("{id}.md"));
            let sha = local_sha(&global);
            if sha.is_some() || exists(&global) {
                return (
                    LocalState::Absent,
                    None,
                    Some(Collision {
                        owner: SourceKind::Global,
                        kit: None,
                        worker: None,
                        version: None,
                        sha256: sha,
                        modified: None,
                        project: None,
                    }),
                );
            }
        }
        // The base kit's `default` is the built-in one's own text: nothing
        // is replaced.
        let own = kit == super::auto::BASE_KIT && id == "default";
        if BUILTIN_AGENTS.contains(&id.as_str()) && !own {
            return (
                LocalState::Absent,
                None,
                Some(Collision {
                    owner: SourceKind::Builtin,
                    kit: None,
                    worker: None,
                    version: None,
                    sha256: None,
                    modified: None,
                    project: None,
                }),
            );
        }
    }
    (LocalState::Absent, None, None)
}

/// Does this file hold something a person wrote here: their own file, or a
/// kit's or worker's copy they edited? Only they can say whether it goes.
fn holds_own_words(c: &Collision) -> bool {
    c.owner == SourceKind::Local || c.modified == Some(true)
}

/// Would this file's default replace what a person wrote? No plan made here
/// says so; one saved by an earlier version may.
pub(super) fn replaces_own_words(file: &PlanFile) -> bool {
    file.default == Some(Decision::Overwrite)
        && file.collision.as_ref().is_some_and(holds_own_words)
}

/// Warning for a collision, worded by owner — the local case is the strongest.
fn collision_issue(path: &str, c: &Collision) -> Issue {
    let version = c
        .version
        .as_deref()
        .map(|v| format!(" {v}"))
        .unwrap_or_default();
    let edited = holds_own_words(c);
    let (code, message) = match c.owner {
        SourceKind::Worker => (
            "agent_overwrite",
            format!(
                "{path} came from worker {}{version} and {}.",
                c.worker.as_deref().unwrap_or("?"),
                if edited {
                    "was edited in this project; replacing it loses those edits"
                } else {
                    "will be replaced"
                }
            ),
        ),
        SourceKind::Kit => (
            "agent_overwrite_kit",
            format!(
                "{path} belongs to kit {}{version}{}; replacing it {}moves the file to this kit.",
                c.kit.as_deref().unwrap_or("?"),
                if edited {
                    " and was edited in this project"
                } else {
                    ""
                },
                if edited { "loses those edits and " } else { "" },
            ),
        ),
        SourceKind::Local if path.starts_with("agents/") => (
            "agent_overwrite_local",
            format!(
                "{path} was created in this project and does not come from any package; \
                 replacing it loses that profile."
            ),
        ),
        SourceKind::Local => (
            "file_overwrite_local",
            format!("{path} already exists in this project and is not tracked by kits.lock."),
        ),
        SourceKind::Global => (
            "agent_shadows_global",
            format!(
                "{path} shadows your user-global profile of the same id (~/.iii/agents) in this project."
            ),
        ),
        SourceKind::Builtin => (
            "builtin_override",
            format!("{path} replaces a profile built into iii-directory for this whole project."),
        ),
    };
    Issue {
        code: code.to_string(),
        path: Some(path.to_string()),
        message,
    }
}

fn collision_note(c: &Collision) -> String {
    match c.owner {
        SourceKind::Worker => format!(
            "came from worker {}{}",
            c.worker.as_deref().unwrap_or("?"),
            c.version
                .as_deref()
                .map(|v| format!(" {v}"))
                .unwrap_or_default()
        ),
        SourceKind::Kit => format!("belongs to kit {}", c.kit.as_deref().unwrap_or("?")),
        SourceKind::Local => "created in this project".to_string(),
        SourceKind::Global => "user-global profile".to_string(),
        SourceKind::Builtin => "built-in profile".to_string(),
    }
}

/// The plan entry for a file the kit adds (install, or new in an update).
///
/// A path that holds something a person wrote ([`holds_own_words`]) has no
/// default: replacing it is theirs to say. Everything else in the way (an
/// unedited copy of another kit's or a worker's file, a profile the new file
/// only shadows) is replaced by default: nothing of theirs is lost.
fn added_file(
    view: &LocalView<'_>,
    kit: &str,
    detail: &KitDetail,
    path: &str,
    source: &str,
    theirs: &str,
    contents: &mut PlanContents,
) -> PlanFile {
    let (local, ours, collision) = collision_for(view, kit, path, theirs);
    if let (Some(_), Some(text)) = (&ours, view.read(path)) {
        contents.ours.insert(path.to_string(), text);
    }
    let (options, note) = match &collision {
        Some(c) => (
            vec![Decision::Overwrite, Decision::Keep],
            Some(collision_note(c)),
        ),
        None if local == LocalState::Intact => (
            vec![Decision::Overwrite],
            Some("already identical on disk".to_string()),
        ),
        None => (vec![Decision::Overwrite], None),
    };
    let default = (!collision.as_ref().is_some_and(holds_own_words)).then_some(Decision::Overwrite);
    PlanFile {
        path: path.to_string(),
        source: source.to_string(),
        kind: kind_of(path),
        target: None,
        claude_skill: None,
        id: id_of(kit, path, source),
        change: Change::Added,
        local,
        base: None,
        theirs: Some(theirs.to_string()),
        ours,
        collision,
        merge: None,
        conflicts: None,
        default,
        options,
        skipped: false,
        note,
        agent: agent_entry(detail, source),
        agent_changes: None,
        body_changed: None,
        skill: skill_entry(detail, source),
    }
}

// ───────────────────────── coding agents' skill folders ──────────────

/// One kit file of a coding agent's skill folder: install path, source, sha,
/// content.
type ClaudeEntry = (String, String, String, String);

/// The folder a target's file lives under.
fn native_root<'a>(view: &LocalView<'a>, path: &str) -> Result<&'a Path, String> {
    let target = FileTarget::of(path)
        .ok_or_else(|| format!("{path} is not a skill file of a coding agent"))?;
    view.env.target_root(target).ok_or_else(|| {
        format!(
            "the {} target is off",
            target.prefix().trim_end_matches('/')
        )
    })
}

/// sha256 of a coding agent's file on disk: `Ok(None)` only when nothing is
/// there; a link, a folder in its place or a read error is an `Err`.
fn claude_local(view: &LocalView<'_>, path: &str) -> Result<Option<String>, String> {
    let root = native_root(view, path)?;
    let abs = view
        .env
        .abs(path)
        .ok_or_else(|| format!("{path} is not a valid install path"))?;
    claude::read_sha(root, &abs)
}

fn claude_text(view: &LocalView<'_>, path: &str) -> Option<String> {
    let root = native_root(view, path).ok()?;
    let abs = view.env.abs(path)?;
    let bytes = claude::read_text(root, &abs).ok()??;
    String::from_utf8(bytes).ok()
}

/// `~/.claude/skills/<name>` for notes and messages.
fn claude_folder_display(view: &LocalView<'_>, skill: &SkillFolder) -> String {
    view.targets.display_folder(skill)
}

fn claude_issue(code: &str, skill: &SkillFolder, message: String) -> Issue {
    Issue {
        code: code.to_string(),
        path: Some(skill.prefix()),
        message,
    }
}

#[allow(clippy::too_many_arguments)]
fn claude_file(
    kit: &str,
    detail: &KitDetail,
    path: &str,
    source: &str,
    change: Change,
    local: LocalState,
    theirs: Option<&str>,
    ours: Option<String>,
    collision: Option<Collision>,
    default: Option<Decision>,
    options: Vec<Decision>,
    note: Option<String>,
) -> PlanFile {
    PlanFile {
        path: path.to_string(),
        source: source.to_string(),
        kind: FileKind::Skill,
        // `finish` names the target and the skill, from the path.
        target: None,
        claude_skill: None,
        id: id_of(kit, path, source),
        change,
        local,
        base: None,
        theirs: theirs.map(str::to_string),
        ours,
        collision,
        merge: None,
        conflicts: None,
        default,
        options,
        skipped: false,
        note,
        agent: None,
        agent_changes: None,
        body_changed: None,
        skill: skill_entry(detail, source),
    }
}

fn local_collision(sha: Option<String>) -> Collision {
    Collision {
        owner: SourceKind::Local,
        kit: None,
        worker: None,
        version: None,
        sha256: sha,
        modified: None,
        project: None,
    }
}

/// A coding agent's file the plan must leave alone (a link below its skills
/// folder, a folder in its place, a file it cannot read): `keep` is the only
/// choice.
fn blocked_claude_file(
    kit: &str,
    detail: &KitDetail,
    path: &str,
    source: &str,
    change: Change,
    theirs: Option<&str>,
    reason: &str,
) -> PlanFile {
    claude_file(
        kit,
        detail,
        path,
        source,
        change,
        LocalState::Occupied,
        theirs,
        None,
        Some(local_collision(None)),
        Some(Decision::Keep),
        vec![Decision::Keep],
        Some(format!("left as it is: {reason}")),
    )
}

fn blocked_issue(view: &LocalView<'_>, skill: &SkillFolder, reason: &str) -> Issue {
    claude_issue(
        "claude_skill_blocked",
        skill,
        format!(
            "{} cannot be installed for {}: {reason}. It is left as it is; fix it, \
             then remove and install the kit again.",
            claude_folder_display(view, skill),
            skill.target.readers()
        ),
    )
}

/// Plan entries for a coding agent's skill folder the kit adds (an install, or
/// a folder new in an update), classified once for the whole folder:
///
/// * free (no folder, or an empty one) — every file is added;
/// * adopted — its marker names this kit and every file of ours already
///   there is byte-identical (`SKILL.md` included): no decision;
/// * shared — another project installed it through this kit: files that
///   project wrote and nobody edited are replaced by default (a newer
///   version), kept by default (an older one); an edited file, or an owner
///   whose `kits.lock` cannot be read, makes it a decision;
/// * someone else's — no marker, another kit's, an unreadable one, or one
///   left by an earlier install whose files differ: a decision;
/// * blocked — a link below the skills folder, a folder in a file's
///   place, a file that cannot be read: kept, never written.
fn claude_group_files(
    view: &LocalView<'_>,
    kit: &str,
    detail: &KitDetail,
    skill: &SkillFolder,
    entries: &[ClaudeEntry],
    contents: &mut PlanContents,
) -> (Vec<PlanFile>, Option<Issue>) {
    let Some(root) = view.env.target_root(skill.target) else {
        return (Vec::new(), None);
    };
    let folder_disp = claude_folder_display(view, skill);
    let mut locals = Vec::with_capacity(entries.len());
    for (path, ..) in entries {
        match claude_local(view, path) {
            Ok(local) => locals.push(local),
            Err(reason) => {
                let files = entries
                    .iter()
                    .map(|(p, source, sha, _)| {
                        blocked_claude_file(
                            kit,
                            detail,
                            p,
                            source,
                            Change::Added,
                            Some(sha),
                            &reason,
                        )
                    })
                    .collect();
                return (files, Some(blocked_issue(view, skill, &reason)));
            }
        }
    }
    let folder = root.join(&skill.name);
    let added = |(path, source, sha, _): &ClaudeEntry| {
        claude_file(
            kit,
            detail,
            path,
            source,
            Change::Added,
            LocalState::Absent,
            Some(sha),
            None,
            None,
            Some(Decision::Overwrite),
            vec![Decision::Overwrite],
            None,
        )
    };
    let owner = view.claude_owner(root, skill, kit);
    // Owners nobody can read: never written (an overwrite could not record
    // this project as one of them).
    if let FolderOwner::Unreadable(reason) | FolderOwner::Busy(reason) = &owner {
        let reason = format!("its ownership marker cannot be read ({reason})");
        let files = entries
            .iter()
            .map(|(p, source, sha, _)| {
                blocked_claude_file(kit, detail, p, source, Change::Added, Some(sha), &reason)
            })
            .collect();
        return (files, Some(blocked_issue(view, skill, &reason)));
    }
    let ours_or_none = matches!(owner, FolderOwner::Unknown | FolderOwner::ThisKit { .. });
    if !folder.exists() || (ours_or_none && claude::folder_is_free(&folder)) {
        return (entries.iter().map(added).collect(), None);
    }

    let identical = |i: usize| locals[i].as_deref() == Some(entries[i].2.as_str());
    let skill_md = entries.iter().position(|(p, ..)| {
        claude::split_path(p).is_some_and(|(_, _, rest)| rest == claude::SKILL_FILE)
    });
    let all_ours_or_absent = (0..entries.len()).all(|i| locals[i].is_none() || identical(i));
    let intact_file = |i: usize| {
        let (path, source, sha, _) = &entries[i];
        claude_file(
            kit,
            detail,
            path,
            source,
            Change::Added,
            LocalState::Intact,
            Some(sha),
            locals[i].clone(),
            None,
            Some(Decision::Overwrite),
            vec![Decision::Overwrite],
            Some("already identical on disk".into()),
        )
    };
    let keep_ours_text = |contents: &mut PlanContents, i: usize| {
        if locals[i].is_some()
            && let Some(text) = claude_text(view, &entries[i].0)
        {
            contents.ours.insert(entries[i].0.clone(), text);
        }
    };

    // Adopted: this kit's marker, and our files already there.
    if matches!(owner, FolderOwner::ThisKit { .. })
        && skill_md.is_some_and(identical)
        && all_ours_or_absent
    {
        let files = (0..entries.len())
            .map(|i| {
                if identical(i) {
                    intact_file(i)
                } else {
                    added(&entries[i])
                }
            })
            .collect();
        return (files, None);
    }

    // Shared with another project through this kit.
    if let FolderOwner::ThisKit { others } = &owner
        && !others.is_empty()
    {
        let ours_v = semver::Version::parse(&detail.version).ok();
        let newest = others
            .iter()
            .filter(|o| !o.unknown())
            .max_by_key(|o| {
                o.version
                    .as_deref()
                    .and_then(|v| semver::Version::parse(v).ok())
            })
            .or_else(|| others.first())
            .expect("others is not empty");
        let unknown = others.iter().find(|o| o.unknown());
        let downgrade = others.iter().any(|o| {
            match (
                &ours_v,
                o.version
                    .as_deref()
                    .and_then(|v| semver::Version::parse(v).ok()),
            ) {
                (Some(ours), Some(theirs)) => *ours < theirs,
                _ => false,
            }
        });
        // A file someone edited after that project installed it.
        let edited: Vec<usize> = (0..entries.len())
            .filter(|&i| {
                let Some(local) = &locals[i] else {
                    return false;
                };
                !identical(i) && !others.iter().any(|o| o.wrote(&entries[i].0, local))
            })
            .collect();
        let (default, issue) = if let Some(o) = unknown {
            (
                None,
                Some(claude_issue(
                    "claude_skill_shared",
                    skill,
                    format!(
                        "{folder_disp} is also installed by another project, {}, so its files \
                         may hold edits. Replace it with this version (its current files are \
                         saved under .iii/directory/ in this project), or keep it as it is.",
                        o.describe()
                    ),
                )),
            )
        } else if !edited.is_empty() {
            (
                None,
                Some(claude_issue(
                    "claude_skill_edited",
                    skill,
                    format!(
                        "{folder_disp} holds changes nobody's kits.lock records (edited by hand?). \
                         Replace them with this version (the current files are saved under \
                         .iii/directory/ in this project), or keep them."
                    ),
                )),
            )
        } else if downgrade {
            (
                Some(Decision::Keep),
                Some(claude_issue(
                    "claude_skill_downgrade",
                    skill,
                    format!(
                        "{folder_disp} holds {kit} {} from another project ({}); this plan's {} is \
                         older, so the folder is kept unless you choose overwrite.",
                        newest.version.as_deref().unwrap_or("?"),
                        newest.display(),
                        detail.version
                    ),
                )),
            )
        } else {
            (Some(Decision::Overwrite), None)
        };
        let mut files = Vec::with_capacity(entries.len());
        for i in 0..entries.len() {
            // The folder is decided as a whole: a file already identical on
            // disk takes the folder's options and default too, so a folder
            // `keep` (chosen, or the default) writes nothing here and this
            // project never joins the marker through it.
            if identical(i) {
                let mut file = intact_file(i);
                file.default = default;
                file.options = vec![Decision::Overwrite, Decision::Keep];
                files.push(file);
                continue;
            }
            keep_ours_text(contents, i);
            let (path, source, sha, _) = &entries[i];
            files.push(claude_file(
                kit,
                detail,
                path,
                source,
                Change::Added,
                if locals[i].is_some() {
                    LocalState::Occupied
                } else {
                    LocalState::Absent
                },
                Some(sha),
                locals[i].clone(),
                Some(Collision {
                    owner: SourceKind::Kit,
                    kit: Some(kit.to_string()),
                    worker: None,
                    version: newest.version.clone(),
                    sha256: locals[i].clone(),
                    modified: Some(edited.contains(&i) || unknown.is_some()),
                    project: Some(newest.project.display().to_string()),
                }),
                default,
                vec![Decision::Overwrite, Decision::Keep],
                Some(format!(
                    "installed by another project ({}, {})",
                    newest.display(),
                    newest.version.as_deref().unwrap_or("unknown version")
                )),
            ));
        }
        return (files, issue);
    }

    // Someone else's folder: a decision for the whole folder.
    let (collision, note, message) = match &owner {
        FolderOwner::OtherKit(other) => (
            Collision {
                owner: SourceKind::Kit,
                kit: Some(other.clone()),
                ..local_collision(None)
            },
            format!("belongs to kit {other}"),
            format!("{folder_disp} was installed by kit {other}."),
        ),
        FolderOwner::ThisKit { .. } => (
            Collision {
                owner: SourceKind::Kit,
                kit: Some(kit.to_string()),
                ..local_collision(None)
            },
            format!("left by an earlier install of {kit}"),
            format!(
                "{folder_disp} was left by an earlier install of {kit} that no project records \
                 any more, and it differs from this version (it may hold edits)."
            ),
        ),
        FolderOwner::Unreadable(_) | FolderOwner::Busy(_) | FolderOwner::Unknown => (
            local_collision(None),
            format!(
                "a skill named {} already exists in {}",
                skill.name,
                view.targets.display(skill.target)
            ),
            format!("{folder_disp} already exists and was not installed by {kit}."),
        ),
    };
    let mut files = Vec::with_capacity(entries.len());
    for i in 0..entries.len() {
        keep_ours_text(contents, i);
        let (path, source, sha, _) = &entries[i];
        files.push(claude_file(
            kit,
            detail,
            path,
            source,
            Change::Added,
            if locals[i].is_some() {
                LocalState::Occupied
            } else {
                LocalState::Absent
            },
            Some(sha),
            locals[i].clone(),
            Some(Collision {
                sha256: locals[i].clone(),
                ..collision.clone()
            }),
            None,
            vec![Decision::Overwrite, Decision::Keep],
            Some(note.clone()),
        ));
    }
    let issue = claude_issue(
        "claude_skill_exists",
        skill,
        format!(
            "{message} Replace it with the kit's skill (its current files are saved under \
             .iii/directory/ in this project), or keep yours: the kit's version is then not \
             installed."
        ),
    );
    (files, Some(issue))
}

/// Why a coding agent's file this project lets go of must stay on disk:
/// another project still records it, or the folder's owners cannot be
/// known. `None` when this project is the only owner.
fn claude_still_used(
    view: &LocalView<'_>,
    kit: &str,
    path: &str,
    owners: &mut BTreeMap<SkillFolder, FolderOwner>,
) -> Option<String> {
    let skill = SkillFolder::of(path)?;
    let root = view.env.target_root(skill.target)?;
    let owner = owners
        .entry(skill.clone())
        .or_insert_with(|| view.claude_owner(root, &skill, kit));
    match owner {
        FolderOwner::Unreadable(reason) | FolderOwner::Busy(reason) => Some(format!(
            "its ownership marker cannot be read ({reason}), so another project may use it"
        )),
        FolderOwner::ThisKit { others } => others
            .iter()
            .find(|o| o.may_use_any() || o.files.contains_key(path))
            .map(|o| format!("also installed by {}", o.describe())),
        // Another kit's install replaced the folder (an overwrite moves the
        // marker): its files are that kit's now, even where they match ours.
        FolderOwner::OtherKit(other) => Some(format!("it now belongs to {other}")),
        // The marker is gone (deleted by hand, or never written): who else
        // uses the folder cannot be known.
        FolderOwner::Unknown => {
            Some("it has no ownership marker, so another project may still use it".to_string())
        }
    }
}

/// Why a coding agent's skill folder is blocked because its marker cannot be
/// read (§4.8); `None` for any other owner. (A marker being changed by
/// another apply is waited for: [`retry_while_busy`].)
fn claude_marker_unreadable(
    view: &LocalView<'_>,
    kit: &str,
    skill: &SkillFolder,
    owners: &mut BTreeMap<SkillFolder, FolderOwner>,
) -> Option<String> {
    let root = view.env.target_root(skill.target)?;
    let owner = owners
        .entry(skill.clone())
        .or_insert_with(|| view.claude_owner(root, skill, kit));
    match owner {
        FolderOwner::Unreadable(reason) => {
            Some(format!("its ownership marker cannot be read ({reason})"))
        }
        _ => None,
    }
}

/// The live owner (`~/projects/acme (1.1.0)`) whose recorded copy of a
/// coding agent's file is the one on disk; `None` when no owner's lock records
/// these bytes (an edit of the user's).
fn claude_written_by(
    view: &LocalView<'_>,
    kit: &str,
    skill: &SkillFolder,
    path: &str,
    local: &str,
    owners: &mut BTreeMap<SkillFolder, FolderOwner>,
) -> Option<String> {
    let root = view.env.target_root(skill.target)?;
    let owner = owners
        .entry(skill.clone())
        .or_insert_with(|| view.claude_owner(root, skill, kit));
    match owner {
        FolderOwner::ThisKit { others } => others
            .iter()
            .find(|o| o.wrote(path, local))
            .map(|o| o.describe()),
        _ => None,
    }
}

/// A coding agent's file new in this version, in a folder this project owns:
/// added when nothing is there, intact when the same bytes are; another
/// owner's copy follows the shared-folder rule (newer wins, older keeps),
/// and anything else (an edit, someone's own file) is a decision.
#[allow(clippy::too_many_arguments)]
fn new_file_in_owned_folder(
    view: &LocalView<'_>,
    kit: &str,
    detail: &KitDetail,
    (path, source, sha): (&str, &str, &str),
    local: Option<String>,
    others: &[claude::OtherOwner],
    contents: &mut PlanContents,
    issues: &mut BTreeMap<SkillFolder, Issue>,
    skill: &SkillFolder,
) -> PlanFile {
    let Some(on_disk) = local else {
        return claude_file(
            kit,
            detail,
            path,
            source,
            Change::Added,
            LocalState::Absent,
            Some(sha),
            None,
            None,
            Some(Decision::Overwrite),
            vec![Decision::Overwrite],
            None,
        );
    };
    if on_disk == sha {
        return claude_file(
            kit,
            detail,
            path,
            source,
            Change::Added,
            LocalState::Intact,
            Some(sha),
            Some(on_disk),
            None,
            Some(Decision::Overwrite),
            vec![Decision::Overwrite],
            Some("already identical on disk".into()),
        );
    }
    if let Some(text) = claude_text(view, path) {
        contents.ours.insert(path.to_string(), text);
    }
    let folder_disp = claude_folder_display(view, skill);
    let version = |o: &claude::OtherOwner| {
        o.version
            .as_deref()
            .and_then(|v| semver::Version::parse(v).ok())
    };
    let writer = others
        .iter()
        .filter(|o| o.wrote(path, &on_disk))
        .max_by_key(|o| version(o));
    let (collision, default, issue) = match writer {
        Some(o) => {
            let older = matches!(
                (semver::Version::parse(&detail.version).ok(), version(o)),
                (Some(ours), Some(theirs)) if ours < theirs
            );
            let collision = Collision {
                owner: SourceKind::Kit,
                kit: Some(kit.to_string()),
                version: o.version.clone(),
                project: Some(o.project.display().to_string()),
                modified: Some(false),
                ..local_collision(Some(on_disk.clone()))
            };
            if older {
                (
                    collision,
                    Some(Decision::Keep),
                    Some(claude_issue(
                        "claude_skill_downgrade",
                        skill,
                        format!(
                            "{folder_disp} holds {kit} {} from another project ({}); this plan's {} \
                             is older, so the folder is kept unless you choose overwrite.",
                            o.version.as_deref().unwrap_or("?"),
                            o.display(),
                            detail.version
                        ),
                    )),
                )
            } else {
                (collision, Some(Decision::Overwrite), None)
            }
        }
        None => (
            local_collision(Some(on_disk.clone())),
            None,
            Some(claude_issue(
                "claude_skill_edited",
                skill,
                format!(
                    "{folder_disp} holds changes nobody's kits.lock records (edited by hand?). \
                     Replace them with this version (the current files are saved under \
                     .iii/directory/ in this project), or keep them."
                ),
            )),
        ),
    };
    if let Some(issue) = issue {
        issues.entry(skill.clone()).or_insert(issue);
    }
    claude_file(
        kit,
        detail,
        path,
        source,
        Change::Added,
        LocalState::Occupied,
        Some(sha),
        Some(on_disk),
        Some(collision),
        default,
        vec![Decision::Overwrite, Decision::Keep],
        Some("a file with this name is already in the folder".into()),
    )
}

/// How an update treats a coding agent's skill folder this project installed.
#[derive(Clone)]
enum InstalledFolder {
    /// This kit's marker, or no folder (or an empty one): file by file, as
    /// any kit file. `others`: the other live owners.
    Ours(Vec<claude::OtherOwner>),
    /// Someone else's now (another kit's marker, or files without a
    /// marker): every file the update would write is one decision for the
    /// folder, with no default.
    Foreign {
        collision: Collision,
        note: String,
        message: String,
    },
    /// Its marker cannot be read: nothing in it is written.
    Blocked(String),
}

fn installed_folder(view: &LocalView<'_>, kit: &str, skill: &SkillFolder) -> InstalledFolder {
    let Some(root) = view.env.target_root(skill.target) else {
        return InstalledFolder::Ours(Vec::new());
    };
    let folder = root.join(&skill.name);
    let disp = claude_folder_display(view, skill);
    match view.claude_owner(root, skill, kit) {
        FolderOwner::ThisKit { others } => InstalledFolder::Ours(others),
        FolderOwner::Unreadable(reason) | FolderOwner::Busy(reason) => {
            InstalledFolder::Blocked(format!("its ownership marker cannot be read ({reason})"))
        }
        FolderOwner::OtherKit(other) => InstalledFolder::Foreign {
            collision: Collision {
                owner: SourceKind::Kit,
                kit: Some(other.clone()),
                ..local_collision(None)
            },
            note: format!("belongs to kit {other} now"),
            message: format!("{disp} now belongs to kit {other}, which replaced this kit's files."),
        },
        FolderOwner::Unknown if !folder.exists() || claude::folder_is_free(&folder) => {
            InstalledFolder::Ours(Vec::new())
        }
        FolderOwner::Unknown => InstalledFolder::Foreign {
            collision: local_collision(None),
            note: "the folder has files but no ownership marker".into(),
            message: format!(
                "{disp} has files but no ownership marker: it may be someone else's skill now, \
                 or its marker was deleted."
            ),
        },
    }
}

fn shared_remove_issue(view: &LocalView<'_>, skill: &SkillFolder, why: &str) -> Issue {
    claude_issue(
        "claude_skill_shared_remove",
        skill,
        format!(
            "{} is kept: {why}. Choosing remove deletes it anyway.",
            claude_folder_display(view, skill)
        ),
    )
}

/// Workers the kit declares, against what Compose has.
fn plan_workers(
    view: &LocalView<'_>,
    kit: &str,
    detail: &KitDetail,
    previous: Option<&BTreeMap<String, String>>,
) -> Vec<PlanWorker> {
    let others = |name: &str| -> Vec<String> {
        view.lock
            .kits
            .iter()
            .filter(|(k, locked)| k.as_str() != kit && locked.workers.contains_key(name))
            .map(|(k, _)| k.clone())
            .collect()
    };
    let mut out = Vec::new();
    for w in &detail.workers {
        let declared = view.declared.get(&w.name);
        let range_from = previous.and_then(|p| p.get(&w.name)).cloned();
        let installed = declared.and_then(|d| d.resolved.clone());
        let action = match declared {
            _ if w.no_build_for.is_some() => WorkerAction::None,
            None => WorkerAction::Add,
            Some(d) if d.path => WorkerAction::None,
            Some(d) => {
                let fits = installed.as_deref().and_then(|v| satisfies(&w.range, v));
                if fits == Some(false) {
                    WorkerAction::Update
                } else if range_from.as_deref().is_some_and(|from| from != w.range)
                    && d.selector.as_deref() == range_from.as_deref()
                {
                    WorkerAction::Redeclare
                } else {
                    WorkerAction::None
                }
            }
        };
        out.push(PlanWorker {
            name: w.name.clone(),
            range: Some(w.range.clone()),
            range_from: range_from.filter(|from| from != &w.range),
            installed,
            declared: declared.and_then(|d| d.selector.clone()),
            container: declared.map(|d| d.container.clone()),
            action,
            to: w.resolved.clone(),
            kind: w.kind.clone(),
            description: w.description.clone(),
            path: declared.is_some_and(|d| d.path),
            used_by: others(&w.name),
            registry_url: view.env.worker_web_url(&w.name),
        });
    }
    if let Some(previous) = previous {
        for (name, range) in previous {
            if detail.workers.iter().any(|w| &w.name == name) {
                continue;
            }
            let declared = view.declared.get(name);
            out.push(PlanWorker {
                name: name.clone(),
                range: None,
                range_from: Some(range.clone()),
                installed: declared.and_then(|d| d.resolved.clone()),
                declared: declared.and_then(|d| d.selector.clone()),
                container: declared.map(|d| d.container.clone()),
                action: if declared.is_some_and(|d| !d.path) {
                    WorkerAction::Remove
                } else {
                    WorkerAction::None
                },
                to: None,
                kind: None,
                description: None,
                path: declared.is_some_and(|d| d.path),
                used_by: others(name),
                registry_url: view.env.worker_web_url(name),
            });
        }
    }
    out
}

/// The kit's workers this computer can't run: it installs without them. Not said of one the project already has at a
/// version the kit takes (or from a path), nor again on an update: `previous` is what the kit installed before asked for,
/// and any warning makes a plan wait for a person.
fn warn_workers_without_a_build(
    view: &LocalView<'_>,
    detail: &KitDetail,
    previous: Option<&BTreeMap<String, String>>,
    warnings: &mut Vec<Issue>,
) {
    for w in &detail.workers {
        let Some(host) = &w.no_build_for else {
            continue;
        };
        let left = match view.declared.get(&w.name) {
            None if previous.is_some_and(|p| p.contains_key(&w.name)) => continue,
            None => "the kit installs without it, and what needs it doesn't work here".to_string(),
            Some(d) if d.path => continue,
            Some(d) => match d.resolved.as_deref() {
                Some(v) if satisfies(&w.range, v) == Some(false) => {
                    format!("it stays on {v}, and the kit asks for {}", w.range)
                }
                _ => continue,
            },
        };
        warnings.push(Issue {
            code: "worker_no_build".into(),
            path: None,
            message: format!(
                "{} {} has no build for this computer ({host}): {left}.",
                w.name,
                w.resolved.as_deref().unwrap_or(&w.range),
            ),
        });
    }
}

fn warn_shared_worker_downgrades(
    lock: &KitsLock,
    workers: &[PlanWorker],
    warnings: &mut Vec<Issue>,
) {
    for worker in workers {
        if worker.action != WorkerAction::Update || worker.used_by.is_empty() {
            continue;
        }
        let (Some(from), Some(to)) = (&worker.installed, &worker.to) else {
            continue;
        };
        let (Ok(current), Ok(target)) = (semver::Version::parse(from), semver::Version::parse(to))
        else {
            continue;
        };
        if !target.cmp_precedence(&current).is_lt() {
            continue;
        }
        let name = &worker.name;
        for kit in &worker.used_by {
            let range = &lock.kits[kit].workers[name];
            if satisfies(range, to) == Some(false) {
                warnings.push(Issue {
                    code: "shared_worker_downgrade".into(),
                    path: None,
                    message: format!(
                        "This plan would downgrade {name} from {from} to {to}. \
                         {kit} requires {name} {range}."
                    ),
                });
            }
        }
    }
}

fn needs_compose(workers: &[PlanWorker]) -> bool {
    workers.iter().any(|w| {
        matches!(
            w.action,
            WorkerAction::Add | WorkerAction::Update | WorkerAction::Redeclare
        )
    })
}

fn compose_blocking() -> Issue {
    Issue {
        code: "compose_not_running".into(),
        path: None,
        message: "This kit adds or moves workers, which needs the Compose daemon. Start the \
                  project with `iii compose --up`, then review the plan again."
            .into(),
    }
}

fn deprecation_blocking(kit: &str, d: &Deprecation) -> Issue {
    let mut message = format!("{kit} is deprecated");
    if let Some(m) = d.message.as_deref().filter(|m| !m.is_empty()) {
        message.push_str(&format!(": {m}"));
    }
    if let Some(r) = &d.replaced_by {
        message.push_str(&format!(". Install {r} instead"));
    }
    message.push('.');
    Issue {
        code: "kit_deprecated".into(),
        path: None,
        message,
    }
}

fn agent_changes(old: Option<&AgentEntry>, new: Option<&AgentEntry>) -> AgentChanges {
    let mut out = AgentChanges::default();
    let (Some(old), Some(new)) = (old, new) else {
        return out;
    };
    let mut scalar = |field: &str, a: &Option<String>, b: &Option<String>| {
        if a != b {
            out.fields.insert(field.to_string(), (a.clone(), b.clone()));
        }
    };
    scalar("name", &old.name, &new.name);
    scalar("description", &old.description, &new.description);
    scalar("logo", &old.logo, &new.logo);
    scalar("model", &old.model, &new.model);
    scalar(
        "reasoning_effort",
        &old.reasoning_effort,
        &new.reasoning_effort,
    );
    scalar("extends", &old.extends, &new.extends);
    scalar("icon", &old.icon, &new.icon);
    scalar("color", &old.color, &new.color);
    let diff = |a: &[String], b: &[String]| -> (Vec<String>, Vec<String>) {
        let a: BTreeSet<&String> = a.iter().collect();
        let b: BTreeSet<&String> = b.iter().collect();
        (
            b.difference(&a).map(|s| (*s).clone()).collect(),
            a.difference(&b).map(|s| (*s).clone()).collect(),
        )
    };
    (out.functions_added, out.functions_removed) = diff(&old.functions, &new.functions);
    (out.skills_added, out.skills_removed) = diff(&old.skills, &new.skills);
    out
}

/// What the kit's profiles gain: new workers, newly preloaded functions,
/// model changes. `old` is `None` on install.
fn capabilities(old: Option<&KitDetail>, new: &KitDetail, workers: &[PlanWorker]) -> Capabilities {
    let workers_added = workers
        .iter()
        .filter(|w| w.action == WorkerAction::Add)
        .map(|w| w.name.clone())
        .collect();
    let mut functions_added = Vec::new();
    let mut models_changed = Vec::new();
    for agent in &new.agents {
        let before = old.and_then(|o| o.agents.iter().find(|a| a.id == agent.id));
        let known: BTreeSet<&String> = before
            .map(|b| b.functions.iter().collect())
            .unwrap_or_default();
        for f in &agent.functions {
            if !known.contains(f) {
                functions_added.push(FunctionAdded {
                    agent: agent.id.clone(),
                    function: f.clone(),
                });
            }
        }
        match before {
            Some(b) if b.model != agent.model => models_changed.push(ModelChanged {
                agent: agent.id.clone(),
                from: b.model.clone(),
                to: agent.model.clone(),
            }),
            None if old.is_none() && agent.model.is_some() => models_changed.push(ModelChanged {
                agent: agent.id.clone(),
                from: None,
                to: agent.model.clone(),
            }),
            _ => {}
        }
    }
    Capabilities {
        workers_added,
        functions_added,
        models_changed,
    }
}

/// The skill folders and the files a target has among `paths`.
pub(crate) fn target_counts<'a>(
    target: FileTarget,
    paths: impl Iterator<Item = &'a str>,
) -> (usize, usize) {
    let files: Vec<&str> = paths
        .filter(|p| FileTarget::of(p) == Some(target))
        .collect();
    let skills: BTreeSet<SkillFolder> = files.iter().filter_map(|p| SkillFolder::of(p)).collect();
    (skills.len(), files.len())
}

fn finish(mut plan: Plan) -> Plan {
    for f in &mut plan.files {
        f.target = FileTarget::of(&f.path);
        f.claude_skill = SkillFolder::of(&f.path)
            .filter(|skill| skill.target == FileTarget::ClaudeCode)
            .map(|skill| skill.name);
    }
    let kept = || {
        plan.files
            .iter()
            .filter(|f| f.change != Change::Removed)
            .map(|f| f.path.as_str())
    };
    let (claude_skills, claude_files) = target_counts(FileTarget::ClaudeCode, kept());
    let (agents_skills, agents_skills_files) = target_counts(FileTarget::AgentsSkills, kept());
    let mut counts = PlanCounts {
        agents: plan
            .files
            .iter()
            .filter(|f| f.kind == FileKind::Agent && f.change != Change::Removed)
            .count(),
        skills: plan
            .files
            .iter()
            .filter(|f| {
                f.kind == FileKind::Skill && f.target.is_none() && f.change != Change::Removed
            })
            .count(),
        claude_skills,
        claude_files,
        agents_skills,
        agents_skills_files,
        workers: plan.workers.iter().filter(|w| w.range.is_some()).count(),
        functions: plan.functions.len(),
        ..Default::default()
    };
    for f in &plan.files {
        match f.change {
            Change::Added => counts.added += 1,
            Change::Modified | Change::Kept => counts.modified += 1,
            Change::Removed => counts.removed += 1,
        }
        if f.collision.is_some() {
            counts.collisions += 1;
        }
        if f.merge == Some(MergeStatus::Conflicts) {
            counts.conflicts += 1;
        }
        if f.default.is_none() {
            counts.decisions_required += 1;
        }
    }
    counts.unchanged = plan.counts.unchanged;
    if plan.kind == PlanKind::Update {
        // Update counts describe the target version, not only what moves.
        counts.agents = plan.counts.agents;
        counts.skills = plan.counts.skills;
        counts.claude_skills = plan.counts.claude_skills;
        counts.claude_files = plan.counts.claude_files;
        counts.agents_skills = plan.counts.agents_skills;
        counts.agents_skills_files = plan.counts.agents_skills_files;
    }
    plan.counts = counts;
    plan.review = REVIEW_HINT.replace("<plan_id>", &plan.plan_id);
    plan
}

/// Make a plan, and make it again while a coding agent's skill folder marker
/// it read was being changed by another apply (waiting asynchronously, for
/// up to [`claude::MARKER_LOCK_WAIT`]): such a folder is never planned as
/// kept, so a passing apply never turns into `skipped` entries.
async fn retry_while_busy<T, F, Fut>(view: &LocalView<'_>, mut build: F) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, String>>,
{
    let deadline = std::time::Instant::now() + claude::MARKER_LOCK_WAIT;
    loop {
        let _ = view.take_busy();
        let out = build().await;
        let Some(reason) = view.take_busy() else {
            return out;
        };
        if std::time::Instant::now() >= deadline {
            return Err(format!(
                "D517 claude_marker: {reason}, so no plan was made. Next: make the same call \
                 again in a moment."
            ));
        }
        tokio::time::sleep(claude::MARKER_RETRY).await;
    }
}

/// What the apply checks before it deletes from a coding agent's skill folder:
/// who used each folder this plan may delete from, and, for each of its
/// files whose row told that another owner uses it (`disclosed`), which
/// owners used it (`shared_by`: an explicit `remove` of the file was made
/// knowing those use it, and only those). An edited row says only that it
/// was edited: its file is not recorded, so an explicit `remove` of it
/// still stops for any other owner using it.
fn record_claude_owners(
    view: &LocalView<'_>,
    kit: &str,
    files: &[PlanFile],
    disclosed: &BTreeSet<String>,
    owners: &mut BTreeMap<SkillFolder, FolderOwner>,
    contents: &mut PlanContents,
) {
    for file in files
        .iter()
        .filter(|f| f.change == Change::Removed && f.options.contains(&Decision::Remove))
    {
        let Some(skill) = SkillFolder::of(&file.path) else {
            continue;
        };
        let Some(root) = view.env.target_root(skill.target) else {
            continue;
        };
        let owner = owners
            .entry(skill.clone())
            .or_insert_with(|| view.claude_owner(root, &skill, kit));
        let key = skill.prefix();
        if !contents.claude_owners.contains_key(&key)
            && let Some(seen) = claude::FolderView::of(owner, kit)
        {
            contents.claude_owners.insert(key.clone(), seen);
        }
        if !disclosed.contains(&file.path) {
            continue;
        }
        let users: BTreeSet<String> = match &*owner {
            FolderOwner::ThisKit { others } => others
                .iter()
                .filter(|o| o.may_use_any() || o.files.contains_key(&file.path))
                .map(|o| o.key.clone())
                .collect(),
            _ => BTreeSet::new(),
        };
        if !users.is_empty()
            && let Some(seen) = contents.claude_owners.get_mut(&key)
        {
            seen.shared_by.insert(file.path.clone(), users);
        }
    }
}

/// Build an install plan for `detail` (the resolved target version).
pub async fn build_install_plan(
    view: &LocalView<'_>,
    registry: &dyn KitRegistry,
    detail: &KitDetail,
    requested: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(Plan, PlanContents), String> {
    retry_while_busy(view, || {
        build_install_plan_once(view, registry, detail, requested, now)
    })
    .await
}

async fn build_install_plan_once(
    view: &LocalView<'_>,
    registry: &dyn KitRegistry,
    detail: &KitDetail,
    requested: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(Plan, PlanContents), String> {
    let kit = detail.id.clone();
    let files = registry.files(&kit, &detail.version).await?;
    let functions = registry
        .functions(&kit, &detail.version)
        .await
        .unwrap_or_default();
    let mut contents = PlanContents::default();
    let mut plan_files = Vec::new();
    let (index, mut warnings) = index_files(&kit, &files, &view.targets);
    let mut groups: BTreeMap<SkillFolder, Vec<ClaudeEntry>> = BTreeMap::new();
    for (path, (source, sha, content)) in index {
        contents.blobs.insert(sha.clone(), content.clone());
        if let Some(skill) = SkillFolder::of(&path) {
            groups
                .entry(skill)
                .or_default()
                .push((path, source, sha, content));
            continue;
        }
        let file = added_file(view, &kit, detail, &path, &source, &sha, &mut contents);
        if let Some(c) = &file.collision {
            warnings.push(collision_issue(&path, c));
        }
        plan_files.push(file);
    }
    for (skill, entries) in &groups {
        let (files, issue) = claude_group_files(view, &kit, detail, skill, entries, &mut contents);
        plan_files.extend(files);
        warnings.extend(issue);
    }
    sort_files(&mut plan_files);
    let workers = plan_workers(view, &kit, detail, None);
    warn_shared_worker_downgrades(view.lock, &workers, &mut warnings);
    warn_workers_without_a_build(view, detail, None, &mut warnings);
    let mut blocking = Vec::new();
    if let Some(d) = &detail.deprecation {
        blocking.push(deprecation_blocking(&kit, d));
    }
    if needs_compose(&workers) && !view.compose_available {
        blocking.push(compose_blocking());
    }
    let caps = capabilities(None, detail, &workers);
    let plan = Plan {
        plan_id: new_plan_id(),
        kind: PlanKind::Install,
        kit: kit.clone(),
        from: None,
        to: Some(detail.version.clone()),
        requested: requested.to_string(),
        bump: None,
        major: false,
        author: Some(detail.author.clone()),
        description: detail.description.clone(),
        license: detail.license.clone(),
        repo: detail.repo.clone(),
        published_at: detail.published_at.clone(),
        registry_url: view.env.kit_web_url(&kit),
        notes: detail.notes.clone(),
        deprecation: detail.deprecation.clone(),
        workers,
        files: plan_files,
        capabilities: caps,
        functions,
        warnings,
        blocking,
        counts: PlanCounts::default(),
        claude_code: view.targets.claude_code.clone(),
        agents_skills: view.targets.agents_skills.clone(),
        created_at: now_rfc3339(now),
        expires_at: now_rfc3339(now + chrono::Duration::hours(PLAN_TTL_HOURS)),
        review: String::new(),
    };
    Ok((finish(plan), contents))
}

/// Build an update plan from the installed `locked` version to `detail`.
pub async fn build_update_plan(
    view: &LocalView<'_>,
    registry: &dyn KitRegistry,
    locked: &LockedKit,
    detail: &KitDetail,
    requested: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(Plan, PlanContents), String> {
    retry_while_busy(view, || {
        build_update_plan_once(view, registry, locked, detail, requested, now)
    })
    .await
}

async fn build_update_plan_once(
    view: &LocalView<'_>,
    registry: &dyn KitRegistry,
    locked: &LockedKit,
    detail: &KitDetail,
    requested: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(Plan, PlanContents), String> {
    let kit = detail.id.clone();
    let files = registry.files(&kit, &detail.version).await?;
    let functions = registry
        .functions(&kit, &detail.version)
        .await
        .unwrap_or_default();
    let old_detail = registry.detail(&kit, &locked.version).await.ok().flatten();
    let (new_files, mut warnings) = index_files(&kit, &files, &view.targets);
    let mut contents = PlanContents::default();
    let mut plan_files = Vec::new();
    let mut unchanged = 0usize;
    // A same-version plan is a repair: it also restores deleted Claude Code files.
    let repair = locked.version == detail.version;

    // Claude Code folders this project installed: folder → every file kept
    // (the user kept their own folder at install).
    let mut installed_groups: BTreeMap<SkillFolder, bool> = BTreeMap::new();
    for (path, f) in &locked.files {
        if let Some(skill) = SkillFolder::of(path) {
            let all_kept = installed_groups.entry(skill).or_insert(true);
            *all_kept &= f.skipped;
        }
    }
    let mut new_groups: BTreeMap<SkillFolder, Vec<ClaudeEntry>> = BTreeMap::new();
    let mut blocked: BTreeMap<SkillFolder, String> = BTreeMap::new();
    let mut shared: BTreeMap<SkillFolder, String> = BTreeMap::new();
    // Removed Claude Code files whose row says another owner uses them.
    let mut disclosed: BTreeSet<String> = BTreeSet::new();
    let mut owners: BTreeMap<SkillFolder, FolderOwner> = BTreeMap::new();
    // Who owns each installed Claude Code folder now, and the folder-wide
    // warnings that follow from it.
    let mut statuses: BTreeMap<SkillFolder, InstalledFolder> = BTreeMap::new();
    let mut folder_issues: BTreeMap<SkillFolder, Issue> = BTreeMap::new();

    let paths: BTreeSet<String> = new_files
        .keys()
        .cloned()
        // With the target off, this project's Claude Code entries are left
        // as they are (the apply carries them over).
        .chain(
            locked
                .files
                .keys()
                .filter(|p| view.targets.covers(p))
                .cloned(),
        )
        .collect();
    for path in paths {
        let new = new_files.get(&path);
        let old = locked.files.get(&path);
        let skill = SkillFolder::of(&path);
        // A Claude Code folder new in this version is classified as a whole.
        if let (None, Some((source, sha, content)), Some(folder)) = (old, new, &skill)
            && !installed_groups.contains_key(folder)
        {
            contents.blobs.insert(sha.clone(), content.clone());
            new_groups.entry(folder.clone()).or_default().push((
                path.clone(),
                source.clone(),
                sha.clone(),
                content.clone(),
            ));
            continue;
        }
        let status = skill.as_ref().map(|folder| {
            statuses
                .entry(folder.clone())
                .or_insert_with(|| installed_folder(view, &kit, folder))
                .clone()
        });
        let local = match &skill {
            None => view.env.abs(&path).as_deref().and_then(local_sha),
            Some(folder) => match claude_local(view, &path).and_then(|local| match &status {
                Some(InstalledFolder::Blocked(reason)) => Err(reason.clone()),
                _ => Ok(local),
            }) {
                Ok(local) => local,
                Err(reason) => {
                    let restore = repair
                        && old.is_some_and(|o| !o.skipped)
                        && matches!(claude_local(view, &path), Ok(None));
                    if let (Some(old), Some((_, sha, _))) = (old, new)
                        && &old.sha256 == sha
                        && !restore
                    {
                        unchanged += 1;
                        continue;
                    }
                    if old.is_some_and(|o| o.skipped) && new.is_none() {
                        continue;
                    }
                    let source = new
                        .map(|(source, ..)| source.clone())
                        .or_else(|| source_for_install_path(&kit, &path))
                        .unwrap_or_else(|| path.clone());
                    let change = match (old, new) {
                        (None, _) => Change::Added,
                        (Some(_), Some(_)) => Change::Modified,
                        (Some(_), None) => Change::Removed,
                    };
                    let theirs = new.map(|(_, sha, _)| sha.as_str());
                    plan_files.push(blocked_claude_file(
                        &kit, detail, &path, &source, change, theirs, &reason,
                    ));
                    blocked.entry(folder.clone()).or_insert(reason);
                    continue;
                }
            },
        };
        // A file new in a folder whose files the user kept at install.
        if let (None, Some((source, sha, content)), Some(folder)) = (old, new, &skill)
            && installed_groups.get(folder) == Some(&true)
        {
            contents.blobs.insert(sha.clone(), content.clone());
            plan_files.push(claude_file(
                &kit,
                detail,
                &path,
                source,
                Change::Added,
                if local.is_some() {
                    LocalState::Occupied
                } else {
                    LocalState::Absent
                },
                Some(sha),
                local.clone(),
                Some(local_collision(local.clone())),
                Some(Decision::Keep),
                vec![Decision::Keep, Decision::Overwrite],
                Some(format!(
                    "you kept your own {} at install",
                    claude_folder_display(view, folder)
                )),
            ));
            continue;
        }
        // A folder that is someone else's now: whatever the update would
        // write there is one decision for the folder.
        if let (
            Some(folder),
            Some(InstalledFolder::Foreign {
                collision,
                note,
                message,
            }),
        ) = (&skill, &status)
            && installed_groups.get(folder) == Some(&false)
            && !old.is_some_and(|o| o.skipped)
        {
            // Every kit file of the folder that this version changes, adds,
            // or that differs on disk: one decision for the folder, even
            // where the bytes already match (the folder is not this kit's to
            // record files in without one). Only a file both the lock and
            // the disk already hold at this version is left as it is.
            let decide = new.is_some_and(|(_, sha, _)| {
                local.as_deref() != Some(sha.as_str())
                    || old.map(|o| o.sha256.as_str()) != Some(sha.as_str())
            });
            if let (true, Some((source, sha, content))) = (decide, new) {
                contents.blobs.insert(sha.clone(), content.clone());
                if local.is_some()
                    && let Some(text) = claude_text(view, &path)
                {
                    contents.ours.insert(path.clone(), text);
                }
                let mut file = claude_file(
                    &kit,
                    detail,
                    &path,
                    source,
                    if old.is_some() {
                        Change::Modified
                    } else {
                        Change::Added
                    },
                    if local.is_some() {
                        LocalState::Occupied
                    } else {
                        LocalState::Absent
                    },
                    Some(sha),
                    local.clone(),
                    Some(Collision {
                        sha256: local.clone(),
                        ..collision.clone()
                    }),
                    None,
                    vec![Decision::Overwrite, Decision::Keep],
                    Some(note.clone()),
                );
                file.base = old.map(|o| o.sha256.clone());
                plan_files.push(file);
                folder_issues.entry(folder.clone()).or_insert_with(|| {
                    claude_issue(
                        "claude_skill_exists",
                        folder,
                        format!(
                            "{message} Replace it with this version (its current files are \
                             saved under .iii/directory/ in this project), or keep it as it is: \
                             this kit then stops managing the folder."
                        ),
                    )
                });
                continue;
            }
            if old.is_some() && new.is_some() {
                unchanged += 1;
                continue;
            }
        }
        // A file new in this version, in a folder this project owns.
        if let (
            None,
            Some((source, sha, content)),
            Some(folder),
            Some(InstalledFolder::Ours(others)),
        ) = (old, new, &skill, &status)
        {
            contents.blobs.insert(sha.clone(), content.clone());
            plan_files.push(new_file_in_owned_folder(
                view,
                &kit,
                detail,
                (&path, source, sha),
                local.clone(),
                others,
                &mut contents,
                &mut folder_issues,
                folder,
            ));
            continue;
        }
        match (old, new) {
            (None, Some((source, sha, content))) => {
                // Claude Code files new in this version are classified with
                // their folder above; `added_file` knows nothing of markers.
                debug_assert!(skill.is_none(), "{path} reached added_file");
                contents.blobs.insert(sha.clone(), content.clone());
                let file = added_file(view, &kit, detail, &path, source, sha, &mut contents);
                if let Some(c) = &file.collision {
                    warnings.push(collision_issue(&path, c));
                }
                plan_files.push(file);
            }
            (Some(old), Some((source, sha, content))) => {
                if &old.sha256 == sha {
                    if repair && skill.is_some() && !old.skipped && local.is_none() {
                        contents.blobs.insert(sha.clone(), content.clone());
                        plan_files.push(claude_file(
                            &kit,
                            detail,
                            &path,
                            source,
                            Change::Added,
                            LocalState::Missing,
                            Some(sha),
                            None,
                            None,
                            Some(Decision::Kit),
                            vec![Decision::Kit, Decision::Mine],
                            Some(
                                "deleted from the Claude Code skills folder; reinstalling restores it"
                                    .into(),
                            ),
                        ));
                        continue;
                    }
                    unchanged += 1;
                    continue;
                }
                contents.blobs.insert(sha.clone(), content.clone());
                let agent = agent_entry(detail, source);
                let old_agent = old_detail.as_ref().and_then(|d| agent_entry(d, source));
                let changes = (agent.is_some() || old_agent.is_some())
                    .then(|| agent_changes(old_agent.as_ref(), agent.as_ref()));
                let mut file = PlanFile {
                    path: path.clone(),
                    source: source.clone(),
                    kind: kind_of(&path),
                    target: None,
                    claude_skill: None,
                    id: id_of(&kit, &path, source),
                    change: Change::Modified,
                    local: LocalState::Intact,
                    base: Some(old.sha256.clone()),
                    theirs: Some(sha.clone()),
                    ours: local.clone(),
                    collision: None,
                    merge: None,
                    conflicts: None,
                    default: Some(Decision::Kit),
                    options: vec![Decision::Kit],
                    skipped: old.skipped,
                    note: None,
                    agent,
                    agent_changes: changes,
                    body_changed: None,
                    skill: skill_entry(detail, source),
                };
                if old.skipped {
                    file.change = Change::Kept;
                    file.local = if local.is_some() {
                        LocalState::Occupied
                    } else {
                        LocalState::Absent
                    };
                    if skill.is_some() {
                        file.collision = Some(match &status {
                            Some(InstalledFolder::Foreign { collision, .. }) => Collision {
                                sha256: local.clone(),
                                ..collision.clone()
                            },
                            _ => local_collision(local.clone()),
                        });
                    }
                    file.default = Some(Decision::Keep);
                    file.options = vec![Decision::Keep, Decision::Overwrite];
                    file.note = Some(
                        "you kept the existing file at install; the kit's version changed".into(),
                    );
                    if let Some(text) = view.read(&path) {
                        contents.ours.insert(path.clone(), text);
                    }
                    plan_files.push(file);
                    continue;
                }
                let base_text = registry.blob(&old.sha256).await.ok().flatten();
                if let Some(base) = &base_text {
                    contents.blobs.insert(old.sha256.clone(), base.clone());
                    if file.kind == FileKind::Agent {
                        file.body_changed = Some(
                            crate::fs_source::split_frontmatter(base).1
                                != crate::fs_source::split_frontmatter(content).1,
                        );
                    }
                }
                match file_state_of(old, local.as_deref()) {
                    // Already the kit's new version (another project wrote
                    // it, or the user did): nothing to merge.
                    FileState::Edited if local.as_deref() == Some(sha.as_str()) => {
                        file.note = Some("already identical on disk".into());
                    }
                    FileState::Missing => {
                        file.local = LocalState::Missing;
                        file.options = vec![Decision::Kit, Decision::Mine];
                        file.note = Some(
                            "you deleted this file; the update restores it unless you keep it deleted"
                                .into(),
                        );
                    }
                    FileState::Edited => {
                        file.local = LocalState::Edited;
                        let ours_text = view.read(&path).unwrap_or_default();
                        contents.ours.insert(path.clone(), ours_text.clone());
                        file.options = vec![Decision::Kit, Decision::Mine, Decision::Merged];
                        match &base_text {
                            Some(base) => {
                                let merged = three_way(base, &ours_text, content);
                                file.merge = Some(merged.status);
                                if merged.status == MergeStatus::Clean {
                                    file.default = Some(Decision::Merged);
                                    file.note = Some(
                                        "edited by you and changed in the kit; the changes merge cleanly"
                                            .into(),
                                    );
                                    warnings.push(Issue {
                                        code: "local_edits_merged".into(),
                                        path: Some(path.clone()),
                                        message: format!(
                                            "{path} has local edits; the update merges them with the kit's changes."
                                        ),
                                    });
                                } else {
                                    file.default = None;
                                    file.conflicts = Some(merged.conflicts);
                                    file.note = Some(
                                        "edited by you and changed in the kit; the changes conflict"
                                            .into(),
                                    );
                                    warnings.push(Issue {
                                        code: "merge_conflict".into(),
                                        path: Some(path.clone()),
                                        message: format!(
                                            "{path} was edited here and changed in the kit; {} conflict{} need{} a decision.",
                                            merged.conflicts,
                                            if merged.conflicts == 1 { "" } else { "s" },
                                            if merged.conflicts == 1 { "s" } else { "" }
                                        ),
                                    });
                                }
                                contents.merged.insert(path.clone(), merged.content);
                            }
                            None => {
                                file.merge = Some(MergeStatus::Conflicts);
                                file.default = None;
                                file.note = Some(
                                    "edited by you; the installed version is no longer in the registry, so it cannot be merged"
                                        .into(),
                                );
                                warnings.push(Issue {
                                    code: "merge_conflict".into(),
                                    path: Some(path.clone()),
                                    message: format!(
                                        "{path} was edited here and its base is unavailable; choose the kit's version or yours."
                                    ),
                                });
                                file.options = vec![Decision::Kit, Decision::Mine];
                            }
                        }
                    }
                    _ => {}
                }
                plan_files.push(file);
            }
            (Some(old), None) => {
                if old.skipped {
                    continue;
                }
                let source = source_for_install_path(&kit, &path).unwrap_or_else(|| path.clone());
                let state = file_state_of(old, local.as_deref());
                if state == FileState::Missing {
                    // Already gone: the lock simply forgets it.
                    continue;
                }
                if let Some(base) = registry.blob(&old.sha256).await.ok().flatten() {
                    contents.blobs.insert(old.sha256.clone(), base);
                }
                let edited = state == FileState::Edited;
                if edited && let Some(text) = view.read(&path) {
                    contents.ours.insert(path.clone(), text);
                }
                let in_use = match &skill {
                    Some(folder) if !edited => {
                        let why = claude_still_used(view, &kit, &path, &mut owners);
                        if let Some(why) = &why {
                            shared.entry(folder.clone()).or_insert_with(|| why.clone());
                            disclosed.insert(path.clone());
                        }
                        why
                    }
                    _ => None,
                };
                plan_files.push(PlanFile {
                    path: path.clone(),
                    source: source.clone(),
                    kind: kind_of(&path),
                    target: None,
                    claude_skill: None,
                    id: id_of(&kit, &path, &source),
                    change: Change::Removed,
                    local: if edited {
                        LocalState::Edited
                    } else {
                        LocalState::Intact
                    },
                    base: Some(old.sha256.clone()),
                    theirs: None,
                    ours: local.clone(),
                    collision: None,
                    merge: None,
                    conflicts: None,
                    default: Some(if edited || in_use.is_some() {
                        Decision::Keep
                    } else {
                        Decision::Remove
                    }),
                    options: vec![Decision::Remove, Decision::Keep],
                    skipped: false,
                    note: Some(if edited {
                        "removed from the kit; you edited it, so it stays as a local file unless you remove it".into()
                    } else if let Some(why) = &in_use {
                        format!("removed from the kit; kept because it is {why}")
                    } else {
                        "removed from the kit".into()
                    }),
                    agent: old_detail.as_ref().and_then(|d| agent_entry(d, &source)),
                    agent_changes: None,
                    body_changed: None,
                    skill: old_detail.as_ref().and_then(|d| skill_entry(d, &source)),
                });
            }
            (None, None) => {}
        }
    }
    for (skill, entries) in &new_groups {
        let (files, issue) = claude_group_files(view, &kit, detail, skill, entries, &mut contents);
        plan_files.extend(files);
        warnings.extend(issue);
    }
    for (folder, reason) in &blocked {
        warnings.push(blocked_issue(view, folder, reason));
    }
    for (folder, why) in &shared {
        warnings.push(shared_remove_issue(view, folder, why));
    }
    warnings.extend(folder_issues.into_values());
    sort_files(&mut plan_files);

    let workers = plan_workers(view, &kit, detail, Some(&locked.workers));
    warn_shared_worker_downgrades(view.lock, &workers, &mut warnings);
    warn_workers_without_a_build(view, detail, Some(&locked.workers), &mut warnings);
    let mut blocking = Vec::new();
    if let Some(d) = &detail.deprecation {
        blocking.push(deprecation_blocking(&kit, d));
    }
    if needs_compose(&workers) && !view.compose_available {
        blocking.push(compose_blocking());
    }
    let major = is_major_jump(&locked.version, &detail.version);
    if major {
        warnings.insert(
            0,
            Issue {
                code: "major_update".into(),
                path: None,
                message: format!(
                    "{} → {} is a major version: expect breaking changes.",
                    locked.version, detail.version
                ),
            },
        );
    }
    let caps = capabilities(old_detail.as_ref(), detail, &workers);
    record_claude_owners(
        view,
        &kit,
        &plan_files,
        &disclosed,
        &mut owners,
        &mut contents,
    );
    let paths = || new_files.keys().map(String::as_str);
    let (claude_skills, claude_files) = target_counts(FileTarget::ClaudeCode, paths());
    let (agents_skills, agents_skills_files) = target_counts(FileTarget::AgentsSkills, paths());
    let plan = Plan {
        plan_id: new_plan_id(),
        kind: PlanKind::Update,
        kit: kit.clone(),
        from: Some(locked.version.clone()),
        to: Some(detail.version.clone()),
        requested: requested.to_string(),
        bump: bump_kind(&locked.version, &detail.version).map(str::to_string),
        major,
        author: Some(detail.author.clone()),
        description: detail.description.clone(),
        license: detail.license.clone(),
        repo: detail.repo.clone(),
        published_at: detail.published_at.clone(),
        registry_url: view.env.kit_web_url(&kit),
        notes: detail.notes.clone(),
        deprecation: detail.deprecation.clone(),
        workers,
        files: plan_files,
        capabilities: caps,
        functions,
        warnings,
        blocking,
        counts: PlanCounts {
            unchanged,
            agents: new_files
                .keys()
                .filter(|p| p.starts_with("agents/"))
                .count(),
            skills: new_files
                .keys()
                .filter(|p| p.starts_with("skills/"))
                .count(),
            claude_skills,
            claude_files,
            agents_skills,
            agents_skills_files,
            ..Default::default()
        },
        claude_code: view.targets.claude_code.clone(),
        agents_skills: view.targets.agents_skills.clone(),
        created_at: now_rfc3339(now),
        expires_at: now_rfc3339(now + chrono::Duration::hours(PLAN_TTL_HOURS)),
        review: String::new(),
    };
    Ok((finish(plan), contents))
}

/// Build a removal plan for an installed kit. Edited files are kept by
/// default; workers are listed but never removed unless asked.
pub async fn build_remove_plan(
    view: &LocalView<'_>,
    kit: &str,
    locked: &LockedKit,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(Plan, PlanContents), String> {
    retry_while_busy(view, || {
        std::future::ready(Ok(build_remove_plan_once(view, kit, locked, now)))
    })
    .await
}

fn build_remove_plan_once(
    view: &LocalView<'_>,
    kit: &str,
    locked: &LockedKit,
    now: chrono::DateTime<chrono::Utc>,
) -> (Plan, PlanContents) {
    let mut contents = PlanContents::default();
    let mut files = Vec::new();
    let mut warnings = Vec::new();
    let mut blocked: BTreeMap<SkillFolder, String> = BTreeMap::new();
    let mut shared: BTreeMap<SkillFolder, String> = BTreeMap::new();
    // Claude Code files whose row says another owner uses them.
    let mut disclosed: BTreeSet<String> = BTreeSet::new();
    let mut owners: BTreeMap<SkillFolder, FolderOwner> = BTreeMap::new();
    for (path, entry) in &locked.files {
        if entry.skipped {
            continue;
        }
        let skill = SkillFolder::of(path);
        let source = source_for_install_path(kit, path).unwrap_or_else(|| path.clone());
        let local = match &skill {
            None => view.env.abs(path).as_deref().and_then(local_sha),
            // With the target off the folder is unknown: the lock forgets
            // these entries and no file is touched.
            Some(_) if !view.targets.covers(path) => continue,
            Some(folder) => match claude_local(view, path) {
                Ok(local) => local,
                Err(reason) => {
                    let detail = KitDetail::default();
                    let mut file = blocked_claude_file(
                        kit,
                        &detail,
                        path,
                        &source,
                        Change::Removed,
                        None,
                        &reason,
                    );
                    file.base = Some(entry.sha256.clone());
                    files.push(file);
                    blocked.entry(folder.clone()).or_insert(reason);
                    continue;
                }
            },
        };
        let state = file_state_of(entry, local.as_deref());
        if state == FileState::Missing {
            continue;
        }
        // A folder whose marker cannot be read is blocked (§4.8): who else
        // uses it cannot be known, and the apply would not delete from it.
        if let Some(folder) = &skill
            && let Some(reason) = claude_marker_unreadable(view, kit, folder, &mut owners)
        {
            let mut file = blocked_claude_file(
                kit,
                &KitDetail::default(),
                path,
                &source,
                Change::Removed,
                None,
                &reason,
            );
            file.base = Some(entry.sha256.clone());
            files.push(file);
            blocked.entry(folder.clone()).or_insert(reason);
            continue;
        }
        let differs = state == FileState::Edited;
        // A Claude Code file whose bytes are another live owner's recorded
        // copy was written by that project's install (it updated the shared
        // folder), not edited here: `written_by` in `kits::get`.
        let written_by = match (&skill, &local) {
            (Some(folder), Some(sha)) if differs => {
                claude_written_by(view, kit, folder, path, sha, &mut owners)
            }
            _ => None,
        };
        let edited = differs && written_by.is_none();
        if let Some(text) = view.read(path) {
            contents.ours.insert(path.clone(), text);
        }
        let in_use = match &skill {
            Some(_) if written_by.is_some() => {
                written_by.map(|who| format!("also installed by {who}"))
            }
            Some(_) if !edited => claude_still_used(view, kit, path, &mut owners),
            _ => None,
        };
        if let (Some(folder), Some(why)) = (&skill, &in_use) {
            shared.entry(folder.clone()).or_insert_with(|| why.clone());
            disclosed.insert(path.clone());
        }
        if edited {
            warnings.push(Issue {
                code: "edited_file_kept".into(),
                path: Some(path.clone()),
                message: format!(
                    "{path} was edited in this project; it is kept unless you choose to delete it."
                ),
            });
        }
        files.push(PlanFile {
            path: path.clone(),
            source: source.clone(),
            kind: kind_of(path),
            target: None,
            claude_skill: None,
            id: id_of(kit, path, &source),
            change: Change::Removed,
            local: if differs {
                LocalState::Edited
            } else {
                LocalState::Intact
            },
            base: Some(entry.sha256.clone()),
            theirs: None,
            ours: local,
            collision: None,
            merge: None,
            conflicts: None,
            default: Some(if edited || in_use.is_some() {
                Decision::Keep
            } else {
                Decision::Remove
            }),
            options: vec![Decision::Remove, Decision::Keep],
            skipped: false,
            note: if edited {
                Some("edited by you".to_string())
            } else {
                in_use.map(|why| format!("kept: {why}"))
            },
            agent: None,
            agent_changes: None,
            body_changed: None,
            skill: None,
        });
    }
    for (folder, reason) in &blocked {
        warnings.push(blocked_issue(view, folder, reason));
    }
    for (folder, why) in &shared {
        warnings.push(shared_remove_issue(view, folder, why));
    }
    sort_files(&mut files);
    let others = |name: &str| -> Vec<String> {
        view.lock
            .kits
            .iter()
            .filter(|(k, l)| k.as_str() != kit && l.workers.contains_key(name))
            .map(|(k, _)| k.clone())
            .collect()
    };
    let workers = locked
        .workers
        .iter()
        .map(|(name, range)| {
            let declared = view.declared.get(name);
            PlanWorker {
                name: name.clone(),
                range: None,
                range_from: Some(range.clone()),
                installed: declared.and_then(|d| d.resolved.clone()),
                declared: declared.and_then(|d| d.selector.clone()),
                container: declared.map(|d| d.container.clone()),
                action: if declared.is_some_and(|d| !d.path) {
                    WorkerAction::Remove
                } else {
                    WorkerAction::None
                },
                to: None,
                kind: None,
                description: None,
                path: declared.is_some_and(|d| d.path),
                used_by: others(name),
                registry_url: view.env.worker_web_url(name),
            }
        })
        .collect();
    record_claude_owners(view, kit, &files, &disclosed, &mut owners, &mut contents);
    let plan = Plan {
        plan_id: new_plan_id(),
        kind: PlanKind::Remove,
        kit: kit.to_string(),
        from: Some(locked.version.clone()),
        to: None,
        requested: locked.requested.clone(),
        bump: None,
        major: false,
        author: None,
        description: None,
        license: None,
        repo: None,
        published_at: None,
        registry_url: view.env.kit_web_url(kit),
        notes: None,
        deprecation: None,
        workers,
        files,
        capabilities: Capabilities::default(),
        functions: Vec::new(),
        warnings,
        blocking: Vec::new(),
        counts: PlanCounts::default(),
        claude_code: view.targets.claude_code.clone(),
        agents_skills: view.targets.agents_skills.clone(),
        created_at: now_rfc3339(now),
        expires_at: now_rfc3339(now + chrono::Duration::hours(PLAN_TTL_HOURS)),
        review: String::new(),
    };
    (finish(plan), contents)
}

fn file_state_of(entry: &super::lock::LockedFile, local: Option<&str>) -> FileState {
    let unskipped = super::lock::LockedFile {
        sha256: entry.sha256.clone(),
        skipped: false,
    };
    super::lock::file_state(&unskipped, local)
}

/// Review order: profiles, skills, then the copies per coding agents' target,
/// each by path.
fn sort_files(files: &mut [PlanFile]) {
    files.sort_by(|a, b| {
        let rank = |f: &PlanFile| match FileTarget::of(&f.path) {
            Some(FileTarget::ClaudeCode) => 2u8,
            Some(FileTarget::AgentsSkills) => 3,
            None => (f.kind == FileKind::Skill) as u8,
        };
        rank(a).cmp(&rank(b)).then_with(|| a.path.cmp(&b.path))
    });
}

/// Compact form for lists and chat cards: no file entries.
pub fn summary(plan: &Plan) -> Value {
    json!({
        "plan_id": plan.plan_id,
        "kind": plan.kind,
        "kit": plan.kit,
        "from": plan.from,
        "to": plan.to,
        "major": plan.major,
        "counts": plan.counts,
        "warnings": plan.warnings.len(),
        "blocking": plan.blocking.len(),
        "created_at": plan.created_at,
        "expires_at": plan.expires_at,
    })
}

/// Can `download-kit apply=true` apply this plan without a human?
pub fn auto_applicable(plan: &Plan) -> bool {
    plan.warnings.is_empty() && plan.blocking.is_empty() && plan.counts.decisions_required == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A home with `folders` in it, and the config whose defaults are there.
    fn home(folders: &[&str]) -> (tempfile::TempDir, SkillsConfig) {
        let home = tempfile::tempdir().unwrap();
        for folder in folders {
            std::fs::create_dir_all(home.path().join(folder)).unwrap();
        }
        let at = |folder: &str| Some(home.path().join(folder).display().to_string());
        let cfg = SkillsConfig {
            claude_skills_folder: at(".claude/skills"),
            kit_agents_skills_folder: at(".agents/skills"),
            ..Default::default()
        };
        (home, cfg)
    }

    #[test]
    fn only_agents_on_the_machine_get_a_folder() {
        let (h, cfg) = home(&[]);
        assert_eq!(agent_folders(&cfg, Some(h.path())), (None, None, vec![]));

        let (h, cfg) = home(&[".claude"]);
        let (claude, agents, readers) = agent_folders(&cfg, Some(h.path()));
        assert_eq!(claude, Some(h.path().join(".claude/skills")));
        assert_eq!((agents, readers), (None, vec![]));

        let (h, cfg) = home(&[".codex", ".config/opencode"]);
        let (claude, agents, readers) = agent_folders(&cfg, Some(h.path()));
        assert_eq!(claude, None);
        assert_eq!(agents, Some(h.path().join(".agents/skills")));
        assert_eq!(readers, vec!["Codex", "OpenCode"]);

        // Antigravity keeps its folder inside Gemini CLI's.
        let (h, cfg) = home(&[".gemini/antigravity-cli"]);
        let (claude, agents, readers) = agent_folders(&cfg, Some(h.path()));
        assert_eq!(claude, None);
        assert_eq!(agents, Some(h.path().join(".agents/skills")));
        assert_eq!(readers, vec!["Gemini CLI", "Antigravity"]);

        // `~/.agents` alone: someone uses the convention, nobody to name.
        let (h, cfg) = home(&[".agents"]);
        let (_, agents, readers) = agent_folders(&cfg, Some(h.path()));
        assert_eq!(agents, Some(h.path().join(".agents/skills")));
        assert!(readers.is_empty());
    }

    #[test]
    fn a_folder_the_operator_set_is_always_used_and_null_never() {
        let (h, mut cfg) = home(&[".claude", ".codex"]);
        cfg.claude_skills_folder = None;
        cfg.kit_agents_skills_folder = Some(String::new());
        assert_eq!(agent_folders(&cfg, Some(h.path())), (None, None, vec![]));

        let (h, mut cfg) = home(&[]);
        let own = h.path().join("project/.claude/skills");
        cfg.claude_skills_folder = Some(own.display().to_string());
        let (claude, agents, _) = agent_folders(&cfg, Some(h.path()));
        assert_eq!((claude, agents), (Some(own), None));
    }

    /// `~/.claude/skills` and `~/.agents/skills` as one folder: one copy.
    #[cfg(unix)]
    #[test]
    fn one_folder_under_both_names_is_claude_codes() {
        let (h, cfg) = home(&[".claude", ".agents/skills", ".codex"]);
        std::os::unix::fs::symlink(
            h.path().join(".agents/skills"),
            h.path().join(".claude/skills"),
        )
        .unwrap();
        let (claude, agents, readers) = agent_folders(&cfg, Some(h.path()));
        assert_eq!(claude, Some(h.path().join(".claude/skills")));
        assert_eq!((agents, readers), (None, vec![]));
    }
}
