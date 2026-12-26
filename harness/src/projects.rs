//! Chat projects (`harness::projects`, chat-projects phase 1): a named,
//! coloured group of folders on the engine's computer, and the conversations
//! started in them.
//!
//! The store is one JSON document at `projects_file_path`,
//! `{version: 2, revision, projects: [...]}`, replaced atomically on every
//! change, with `revision` going up each time. Writes are serialized inside
//! the harness process. A write never drops a field this harness does not
//! know (a project's or the document's), so a phase-1 client cannot erase
//! later phases' settings.
//!
//! Membership is a pure rule, [`project_of`]: a path belongs to the project
//! whose folder is the longest prefix of it (equal, or followed by `/`). A
//! folder may sit in only one project; a folder nested inside another
//! project's folder is allowed.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::Mutex;

use crate::error::HarnessError;
use crate::json_file;
use crate::types::message::AgentMessage;

const STORE_VERSION: u32 = 2;
/// Project ids are `prj_` + a ULID.
pub const ID_PREFIX: &str = "prj_";
/// The project colours (the clients' twelve swatches). The first six are
/// the original hues, kept by id so stored projects stay valid; the clients
/// paint them as Sky, Lavender, Aqua, Mint, Honey and Rose.
pub const COLORS: [&str; 12] = [
    "blue",
    "purple",
    "teal",
    "green",
    "amber",
    "rose",
    "peach",
    "periwinkle",
    "coral",
    "matcha",
    "orchid",
    "titanium",
];
pub const MAX_NAME_CHARS: usize = 40;
pub const MAX_FOLDERS: usize = 20;
/// `metadata.project_id` value for a conversation kept out of every project
/// on purpose (D8): the harness never stamps it again.
pub const NONE: &str = "none";
/// The session metadata key naming a conversation's project (D25).
pub const METADATA_KEY: &str = "project_id";

/// One project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Project {
    /// `prj_` + a ULID, made by the server.
    pub id: String,
    /// 1-40 characters, trimmed, unique on the engine without regard to case.
    pub name: String,
    /// One of `COLORS`: `blue`, `purple`, `teal`, `green`, `amber`, `rose`,
    /// `peach`, `periwinkle`, `coral`, `matcha`, `orchid`, `titanium`.
    pub color: String,
    /// 1-20 absolute, normalised folders on the engine's computer.
    pub folders: Vec<String>,
    /// The project's Claude Code account (phase 4); `{mode: "global"}` until
    /// then. Kept whole, whatever fields it carries.
    #[serde(default = "default_account")]
    #[schemars(with = "Map<String, Value>")]
    pub account: Value,
    /// Its account in every other family that pins it, by family id, as
    /// `account` (harness-hub D112): `{codex: {mode: "pinned", account_id}}`.
    /// Absent while it follows each one's default account.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    #[schemars(with = "Option<Map<String, Value>>")]
    pub accounts: Value,
    /// The project's autocompact setting (phase 3); `{mode: "inherit"}`
    /// until then. Kept whole, whatever fields it carries.
    #[serde(default = "default_autocompact")]
    #[schemars(with = "Map<String, Value>")]
    pub autocompact: Value,
    /// Whether the project's Claude Code conversations skip permission
    /// prompts (claude-code-skip-permissions §2): `{mode: "inherit"}` (the
    /// default: the global Chat setting), `{mode: "on"}` or `{mode: "off"}`.
    /// A record stored before it reads as inherit; a stored value this
    /// harness cannot read is kept as written, and counts (and lists) as
    /// off (D10).
    #[serde(default = "crate::skip_permissions::default_project_setting")]
    #[schemars(with = "Map<String, Value>")]
    pub skip_permissions: Value,
    /// Whether a new chat in the project gets a git worktree of its own:
    /// `{mode: "inherit" | "on" | "off", base?, from_remote?}`. `inherit`
    /// follows the Chat setting's `worktrees.new_chats`. The worktree starts
    /// from `base` (absent: the repository's default branch). `from_remote`
    /// says whether that is fetched first; absent, the Chat setting's
    /// `worktrees.from_remote` decides, for `on` as for `inherit`.
    #[serde(default = "crate::project_worktrees::default_worktree")]
    #[schemars(with = "Map<String, Value>")]
    pub worktree: Value,
    /// The project's scripts: `{id, name, command, icon?,
    /// on_worktree_create?, wait?, on_done?}`. In an answer, a script whose
    /// command a person said yes to (`harness::projects::confirm-scripts`) has
    /// `confirmed: true`. It is never stored: sent, it is ignored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<Map<String, Value>>")]
    pub scripts: Vec<Value>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    /// Fields a later harness wrote; kept on every write.
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Map<String, Value>,
}

pub fn default_account() -> Value {
    json!({ "mode": "global" })
}

pub fn default_autocompact() -> Value {
    json!({ "mode": "inherit" })
}

/// The store document.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectsDocument {
    pub version: u32,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub projects: Vec<Project>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for ProjectsDocument {
    fn default() -> Self {
        Self {
            version: STORE_VERSION,
            revision: 0,
            projects: Vec::new(),
            extra: Map::new(),
        }
    }
}

// ── pure rules ──

/// Whether `path` lies in `folder`: equal, or `folder` followed by `/`.
pub fn folder_contains(folder: &str, path: &str) -> bool {
    if folder == "/" {
        return path.starts_with('/');
    }
    path == folder
        || (path.len() > folder.len()
            && path.starts_with(folder)
            && path.as_bytes()[folder.len()] == b'/')
}

/// The project a path belongs to, and the folder that decided it: the one
/// whose folder is the longest prefix of `path` (equal, or a prefix
/// followed by `/`). `None` when no folder contains it.
pub fn project_and_folder_of<'a>(
    path: &str,
    projects: &'a [Project],
) -> Option<(&'a Project, &'a str)> {
    let path = trim_trailing_slashes(path);
    projects
        .iter()
        .flat_map(|project| {
            project
                .folders
                .iter()
                .map(move |folder| (project, folder.as_str()))
        })
        .filter(|(_, folder)| folder_contains(folder, path))
        .max_by_key(|(_, folder)| folder.len())
}

/// `projectOf(path, projects)`: the project a path belongs to (see
/// [`project_and_folder_of`]).
pub fn project_of<'a>(path: &str, projects: &'a [Project]) -> Option<&'a Project> {
    project_and_folder_of(path, projects).map(|(project, _)| project)
}

fn trim_trailing_slashes(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() && path.starts_with('/') {
        "/"
    } else {
        trimmed
    }
}

/// A folder as the store keeps it: `~` expanded to `home`, absolute, `.` and
/// `..` resolved lexically, no repeated or trailing slash.
pub fn normalize_folder(raw: &str, home: Option<&str>) -> Result<String, HarnessError> {
    let trimmed = raw.trim();
    let expanded: String = if trimmed == "~" || trimmed.starts_with("~/") {
        let Some(home) = home.filter(|home| !home.is_empty()) else {
            return Err(folder_not_absolute(trimmed));
        };
        format!("{}{}", home.trim_end_matches('/'), &trimmed[1..])
    } else {
        trimmed.to_string()
    };
    if !expanded.starts_with('/') {
        return Err(folder_not_absolute(trimmed));
    }
    let mut parts: Vec<String> = Vec::new();
    for component in Path::new(&expanded).components() {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::ParentDir => {
                parts.pop();
            }
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    Ok(format!("/{}", parts.join("/")))
}

fn folder_not_absolute(raw: &str) -> HarnessError {
    HarnessError::rejected(
        "folder_not_absolute",
        format!("{raw} is not an absolute path"),
        json!({ "folder": raw }),
    )
}

/// The name as stored: trimmed, 1-40 characters.
pub fn normalize_name(raw: &str) -> Result<String, HarnessError> {
    let name = raw.trim();
    let chars = name.chars().count();
    if chars == 0 {
        return Err(HarnessError::rejected(
            "bad_name",
            "Name is required",
            json!({}),
        ));
    }
    if chars > MAX_NAME_CHARS {
        return Err(HarnessError::rejected(
            "bad_name",
            format!("A project name has at most {MAX_NAME_CHARS} characters"),
            json!({}),
        ));
    }
    Ok(name.to_string())
}

pub fn validate_color(color: &str) -> Result<String, HarnessError> {
    let color = color.trim();
    if COLORS.contains(&color) {
        Ok(color.to_string())
    } else {
        Err(HarnessError::rejected(
            "bad_color",
            format!(
                "{color:?} is not a project colour; use one of {}",
                COLORS.join(", ")
            ),
            json!({ "colors": COLORS }),
        ))
    }
}

/// The folders as stored: normalised, deduplicated in order, 1-20.
pub fn normalize_folders(raw: &[String], home: Option<&str>) -> Result<Vec<String>, HarnessError> {
    let mut folders: Vec<String> = Vec::new();
    for folder in raw {
        let folder = normalize_folder(folder, home)?;
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    if folders.is_empty() {
        return Err(HarnessError::rejected(
            "no_folders",
            "Add at least one folder",
            json!({}),
        ));
    }
    if folders.len() > MAX_FOLDERS {
        return Err(HarnessError::rejected(
            "too_many_folders",
            format!("A project has at most {MAX_FOLDERS} folders"),
            json!({ "max": MAX_FOLDERS }),
        ));
    }
    Ok(folders)
}

/// The project's Claude Code account as stored (chat-projects phase 4):
/// `{mode: "global"}`, or `{mode: "pinned", account_id}` with a tmux
/// account id. Whether that account exists is the turn's to find out
/// (`harness.unknown_account`): an account can go after the pin.
pub fn validate_account(account: &Value) -> Result<Value, HarnessError> {
    let invalid = || {
        HarnessError::rejected(
            "invalid_account",
            "Choose the global account, or one account to pin the project to.",
            json!({ "account": account }),
        )
    };
    match account.get("mode").and_then(Value::as_str) {
        Some("global") => Ok(default_account()),
        Some("pinned") => {
            let id = account
                .get("account_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .ok_or_else(invalid)?;
            Ok(json!({ "mode": "pinned", "account_id": id }))
        }
        _ => Err(invalid()),
    }
}

/// The accounts of other families, by family id, each as [`validate_account`]
/// has it. Claude Code's is the project's `account`.
pub fn validate_accounts(
    accounts: &BTreeMap<String, Value>,
) -> Result<BTreeMap<String, Value>, HarnessError> {
    let checked = |(family, account): (&String, &Value)| {
        if family == crate::accounts::PROVIDER || !crate::accounts_facade::is_family(family) {
            return Err(HarnessError::rejected(
                "invalid_account",
                "`accounts` goes by account family; Claude Code's account is `account`.",
                json!({ "family": family }),
            ));
        }
        Ok((family.clone(), validate_account(account)?))
    };
    accounts.iter().map(checked).collect()
}

/// `stored` with the accounts in `patch`: following the default account is
/// having none.
fn with_accounts(stored: &Value, patch: BTreeMap<String, Value>) -> Value {
    let mut accounts = stored.as_object().cloned().unwrap_or_default();
    for (family, account) in patch {
        if account == default_account() {
            accounts.remove(&family);
        } else {
            accounts.insert(family, account);
        }
    }
    if accounts.is_empty() {
        return Value::Null;
    }
    Value::Object(accounts)
}

/// Refuse `name` when another project (not `own_id`) has it, whatever the case.
pub fn check_name_free(
    name: &str,
    projects: &[Project],
    own_id: Option<&str>,
) -> Result<(), HarnessError> {
    let wanted = name.to_lowercase();
    if let Some(other) = projects
        .iter()
        .filter(|project| Some(project.id.as_str()) != own_id)
        .find(|project| project.name.to_lowercase() == wanted)
    {
        return Err(HarnessError::rejected(
            "name_taken",
            format!("A project named “{}” already exists", other.name),
            json!({ "project_id": other.id, "project_name": other.name }),
        ));
    }
    Ok(())
}

/// Refuse a folder another project (not `own_id`) already lists.
pub fn check_folders_free(
    folders: &[String],
    projects: &[Project],
    own_id: Option<&str>,
    home: Option<&str>,
) -> Result<(), HarnessError> {
    for folder in folders {
        if let Some(other) = projects
            .iter()
            .filter(|project| Some(project.id.as_str()) != own_id)
            .find(|project| project.folders.contains(folder))
        {
            return Err(HarnessError::rejected(
                "folder_taken",
                format!("{} is already in “{}”", tilde(folder, home), other.name),
                json!({
                    "folder": folder,
                    "project_id": other.id,
                    "project_name": other.name,
                }),
            ));
        }
    }
    Ok(())
}

/// `folder` with the home folder written `~`, as the clients show it.
fn tilde(folder: &str, home: Option<&str>) -> String {
    match home.map(|home| home.trim_end_matches('/')) {
        Some(home) if !home.is_empty() && folder_contains(home, folder) => {
            format!("~{}", &folder[home.len()..])
        }
        _ => folder.to_string(),
    }
}

pub fn not_found(id: &str) -> HarnessError {
    HarnessError::rejected(
        "not_found",
        format!("no project {id}"),
        json!({ "project_id": id }),
    )
}

/// The user's home folder, for `~`.
pub fn home_dir() -> Option<String> {
    std::env::var("HOME").ok().filter(|home| !home.is_empty())
}

// ── ids ──

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// A ULID: 48 bits of milliseconds, then 80 random bits, in Crockford
/// base32 (26 characters). Sorted by creation time.
pub fn ulid(now_ms: i64) -> String {
    let random = uuid::Uuid::new_v4().as_u128() & ((1u128 << 80) - 1);
    let value: u128 = ((now_ms.max(0) as u128 & ((1u128 << 48) - 1)) << 80) | random;
    (0..26)
        .rev()
        .map(|index| CROCKFORD[((value >> (index * 5)) & 0x1f) as usize] as char)
        .collect()
}

pub fn new_id() -> String {
    format!("{ID_PREFIX}{}", ulid(AgentMessage::now_ms()))
}

// ── store ──

fn store_error(message: String) -> HarnessError {
    HarnessError::ProjectStore(message)
}

fn storage_path(raw: &str) -> Result<PathBuf, HarnessError> {
    json_file::storage_path(raw, "projects_file_path").map_err(store_error)
}

/// Read the document. A missing file, or a folder catalogue the start-up
/// move has not taken yet, is an empty store.
pub async fn load(path: &Path) -> Result<ProjectsDocument, HarnessError> {
    let Some(bytes) = json_file::read(path).await.map_err(store_error)? else {
        return Ok(ProjectsDocument::default());
    };
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|error| store_error(format!("parse {}: {error}", path.display())))?;
    if crate::folders::is_legacy_catalog(&value) {
        return Ok(ProjectsDocument::default());
    }
    let document: ProjectsDocument = serde_json::from_value(value)
        .map_err(|error| store_error(format!("parse {}: {error}", path.display())))?;
    if document.version != STORE_VERSION {
        return Err(store_error(format!(
            "unsupported projects store version {} in {}; expected {STORE_VERSION}",
            document.version,
            path.display()
        )));
    }
    Ok(document)
}

/// A project to create.
#[derive(Debug, Clone)]
pub struct NewProject {
    pub name: String,
    pub color: String,
    pub folders: Vec<String>,
    /// `{mode: "global"}` (the default) or `{mode: "pinned", account_id}`.
    pub account: Option<Value>,
    /// `{mode: "inherit"}` (the default), `{mode: "off"}` or
    /// `{mode: "tokens", tokens}` (chat-projects phase 3).
    pub autocompact: Option<Value>,
    /// `{mode: "inherit"}` (the default), `{mode: "on"}` or `{mode: "off"}`
    /// (claude-code-skip-permissions §2).
    pub skip_permissions: Option<Value>,
    pub worktree: Option<Value>,
    pub scripts: Option<Vec<Value>>,
}

/// The fields an update changes; `None` keeps the stored value.
#[derive(Debug, Clone, Default)]
pub struct ProjectPatch {
    pub name: Option<String>,
    pub color: Option<String>,
    pub folders: Option<Vec<String>>,
    pub account: Option<Value>,
    pub accounts: Option<BTreeMap<String, Value>>,
    pub autocompact: Option<Value>,
    pub skip_permissions: Option<Value>,
    pub worktree: Option<Value>,
    pub scripts: Option<Vec<Value>>,
}

/// What a write did.
#[derive(Debug, Clone)]
pub struct Written {
    pub revision: u64,
    pub project: Project,
    /// Every project after the write.
    pub projects: Vec<Project>,
    /// The folders this write added to the project (all of them on create).
    pub added_folders: Vec<String>,
}

#[derive(Clone, Default)]
pub struct ProjectsStore {
    gate: Arc<Mutex<()>>,
}

impl ProjectsStore {
    pub async fn list(&self, file_path: &str) -> Result<ProjectsDocument, HarnessError> {
        let path = storage_path(file_path)?;
        let _guard = self.gate.lock().await;
        load(&path).await
    }

    pub async fn create(
        &self,
        file_path: &str,
        input: NewProject,
        home: Option<&str>,
    ) -> Result<Written, HarnessError> {
        let name = normalize_name(&input.name)?;
        let color = validate_color(&input.color)?;
        let folders = normalize_folders(&input.folders, home)?;
        let account = input
            .account
            .as_ref()
            .map(validate_account)
            .transpose()?
            .unwrap_or_else(default_account);
        let autocompact = input
            .autocompact
            .as_ref()
            .map(crate::autocompact::validate_override)
            .transpose()?
            .unwrap_or_else(default_autocompact);
        let skip_permissions = input
            .skip_permissions
            .as_ref()
            .map(crate::skip_permissions::validate_project_setting)
            .transpose()?
            .unwrap_or_else(crate::skip_permissions::default_project_setting);
        let worktree = input
            .worktree
            .as_ref()
            .map(crate::project_worktrees::validate_worktree)
            .transpose()?
            .unwrap_or_else(crate::project_worktrees::default_worktree);
        let scripts = crate::project_worktrees::validate_scripts(
            input.scripts.as_deref().unwrap_or_default(),
        )?;
        let path = storage_path(file_path)?;
        let _guard = self.gate.lock().await;
        let mut document = load(&path).await?;
        check_name_free(&name, &document.projects, None)?;
        check_folders_free(&folders, &document.projects, None, home)?;
        let now = AgentMessage::now_ms();
        let project = Project {
            id: new_id(),
            name,
            color,
            folders: folders.clone(),
            account,
            accounts: Value::Null,
            autocompact,
            skip_permissions,
            worktree,
            scripts,
            created_at_ms: now,
            updated_at_ms: now,
            extra: Map::new(),
        };
        document.projects.push(project.clone());
        document.revision += 1;
        json_file::persist(&path, &document)
            .await
            .map_err(store_error)?;
        Ok(Written {
            revision: document.revision,
            project,
            projects: document.projects,
            added_folders: folders,
        })
    }

    pub async fn update(
        &self,
        file_path: &str,
        id: &str,
        patch: ProjectPatch,
        home: Option<&str>,
    ) -> Result<Written, HarnessError> {
        let name = patch.name.as_deref().map(normalize_name).transpose()?;
        let color = patch.color.as_deref().map(validate_color).transpose()?;
        let folders = patch
            .folders
            .as_deref()
            .map(|folders| normalize_folders(folders, home))
            .transpose()?;
        let account = patch.account.as_ref().map(validate_account).transpose()?;
        let accounts = patch.accounts.as_ref().map(validate_accounts).transpose()?;
        let autocompact = patch
            .autocompact
            .as_ref()
            .map(crate::autocompact::validate_override)
            .transpose()?;
        let skip_permissions = patch
            .skip_permissions
            .as_ref()
            .map(crate::skip_permissions::validate_project_setting)
            .transpose()?;
        let worktree = patch
            .worktree
            .as_ref()
            .map(crate::project_worktrees::validate_worktree)
            .transpose()?;
        let scripts = patch
            .scripts
            .as_deref()
            .map(crate::project_worktrees::validate_scripts)
            .transpose()?;
        let path = storage_path(file_path)?;
        let _guard = self.gate.lock().await;
        let mut document = load(&path).await?;
        let index = document
            .projects
            .iter()
            .position(|project| project.id == id)
            .ok_or_else(|| not_found(id))?;
        if let Some(name) = &name {
            check_name_free(name, &document.projects, Some(id))?;
        }
        if let Some(folders) = &folders {
            check_folders_free(folders, &document.projects, Some(id), home)?;
        }
        let project = &mut document.projects[index];
        let mut added_folders = Vec::new();
        let before = project.clone();
        if let Some(name) = name {
            project.name = name;
        }
        if let Some(color) = color {
            project.color = color;
        }
        if let Some(folders) = folders {
            added_folders = folders
                .iter()
                .filter(|folder| !project.folders.contains(folder))
                .cloned()
                .collect();
            project.folders = folders;
        }
        if let Some(account) = account {
            project.account = account;
        }
        if let Some(accounts) = accounts {
            project.accounts = with_accounts(&project.accounts, accounts);
        }
        if let Some(autocompact) = autocompact {
            project.autocompact = autocompact;
        }
        if let Some(skip_permissions) = skip_permissions {
            project.skip_permissions = skip_permissions;
        }
        if let Some(worktree) = worktree {
            project.worktree = worktree;
        }
        if let Some(scripts) = scripts {
            project.scripts = scripts;
        }
        if *project == before {
            let project = project.clone();
            return Ok(Written {
                revision: document.revision,
                project,
                projects: document.projects,
                added_folders,
            });
        }
        project.updated_at_ms = AgentMessage::now_ms().max(before.updated_at_ms);
        let project = project.clone();
        document.revision += 1;
        json_file::persist(&path, &document)
            .await
            .map_err(store_error)?;
        Ok(Written {
            revision: document.revision,
            project,
            projects: document.projects,
            added_folders,
        })
    }

    pub async fn delete(&self, file_path: &str, id: &str) -> Result<Written, HarnessError> {
        let path = storage_path(file_path)?;
        let _guard = self.gate.lock().await;
        let mut document = load(&path).await?;
        let index = document
            .projects
            .iter()
            .position(|project| project.id == id)
            .ok_or_else(|| not_found(id))?;
        let project = document.projects.remove(index);
        document.revision += 1;
        json_file::persist(&path, &document)
            .await
            .map_err(store_error)?;
        Ok(Written {
            revision: document.revision,
            project,
            projects: document.projects,
            added_folders: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(id: &str, name: &str, folders: &[&str]) -> Project {
        Project {
            id: id.into(),
            name: name.into(),
            color: "blue".into(),
            folders: folders.iter().map(|f| f.to_string()).collect(),
            account: default_account(),
            accounts: Value::Null,
            autocompact: default_autocompact(),
            skip_permissions: crate::skip_permissions::default_project_setting(),
            worktree: crate::project_worktrees::default_worktree(),
            scripts: Vec::new(),
            created_at_ms: 1,
            updated_at_ms: 1,
            extra: Map::new(),
        }
    }

    /// The `projectOf` table every surface ports: equal path, prefix with
    /// `/`, prefix without `/`, nested folders, no match.
    #[test]
    fn project_of_table() {
        let projects = vec![
            project("prj_web", "acme-web", &["/w/acme/web", "/w/acme/api"]),
            project("prj_docs", "docs", &["/w/acme/web/docs"]),
            project("prj_root", "everything", &["/srv"]),
        ];
        let id = |path: &str| project_of(path, &projects).map(|p| p.id.as_str());
        // Equal path.
        assert_eq!(id("/w/acme/web"), Some("prj_web"));
        assert_eq!(id("/w/acme/web/"), Some("prj_web"));
        // A prefix followed by `/`.
        assert_eq!(id("/w/acme/api/src/main.rs"), Some("prj_web"));
        // A prefix NOT followed by `/` is another folder.
        assert_eq!(id("/w/acme/webapp"), None);
        assert_eq!(id("/w/acme/api2"), None);
        // Nested folders: the longest prefix wins.
        assert_eq!(id("/w/acme/web/docs"), Some("prj_docs"));
        assert_eq!(id("/w/acme/web/docs/guide"), Some("prj_docs"));
        assert_eq!(id("/w/acme/web/docsite"), Some("prj_web"));
        // No match.
        assert_eq!(id("/w/other"), None);
        assert_eq!(id("/w"), None);
        assert_eq!(id(""), None);
        assert_eq!(id("/srv/x"), Some("prj_root"));
        assert_eq!(
            project_and_folder_of("/w/acme/api/x", &projects).map(|(_, f)| f),
            Some("/w/acme/api")
        );
    }

    #[test]
    fn folders_are_absolute_normalised_and_home_expanded() {
        let home = Some("/home/u");
        assert_eq!(
            normalize_folder("~/work/acme/", home).unwrap(),
            "/home/u/work/acme"
        );
        assert_eq!(normalize_folder("~", home).unwrap(), "/home/u");
        assert_eq!(
            normalize_folder(" /a//b/./c/../d/ ", home).unwrap(),
            "/a/b/d"
        );
        assert_eq!(normalize_folder("/", home).unwrap(), "/");
        for bad in ["work/acme", "./x", "", "~other/x"] {
            let error = normalize_folder(bad, home).unwrap_err();
            assert_eq!(
                error.rejected_code().as_deref(),
                Some("folder_not_absolute"),
                "{bad}"
            );
        }
        assert_eq!(
            normalize_folder("~/x", None)
                .unwrap_err()
                .rejected_code()
                .as_deref(),
            Some("folder_not_absolute")
        );
    }

    #[test]
    fn names_are_trimmed_one_to_forty_and_unique_without_case() {
        assert_eq!(normalize_name("  acme-web ").unwrap(), "acme-web");
        assert_eq!(normalize_name(&"é".repeat(40)).unwrap().chars().count(), 40);
        for bad in ["", "   ", &"x".repeat(41)] {
            assert_eq!(
                normalize_name(bad).unwrap_err().rejected_code().as_deref(),
                Some("bad_name")
            );
        }
        let projects = vec![project("prj_1", "Acme-Web", &["/a"])];
        let taken = check_name_free("acme-web", &projects, None).unwrap_err();
        assert_eq!(taken.rejected_code().as_deref(), Some("name_taken"));
        // Renaming a project to its own name (any case) is fine.
        check_name_free("ACME-WEB", &projects, Some("prj_1")).unwrap();
    }

    #[test]
    fn colours_folder_counts_and_taken_folders_are_checked() {
        for color in COLORS {
            validate_color(color).unwrap();
        }
        assert_eq!(
            validate_color("violet")
                .unwrap_err()
                .rejected_code()
                .as_deref(),
            Some("bad_color")
        );
        assert_eq!(
            normalize_folders(&[], None)
                .unwrap_err()
                .rejected_code()
                .as_deref(),
            Some("no_folders")
        );
        let many: Vec<String> = (0..21).map(|i| format!("/f/{i}")).collect();
        assert_eq!(
            normalize_folders(&many, None)
                .unwrap_err()
                .rejected_code()
                .as_deref(),
            Some("too_many_folders")
        );
        assert_eq!(
            normalize_folders(&["/a/".into(), "/a".into()], None).unwrap(),
            vec!["/a".to_string()]
        );
        let projects = vec![project(
            "prj_billing",
            "billing-api",
            &["/home/u/work/acme/api"],
        )];
        let taken = check_folders_free(
            &["/home/u/work/acme/api".into()],
            &projects,
            None,
            Some("/home/u"),
        )
        .unwrap_err();
        let wire: Value = serde_json::from_str(&taken.to_string()).unwrap();
        assert_eq!(wire["code"], "folder_taken");
        assert_eq!(wire["project_id"], "prj_billing");
        assert_eq!(wire["project_name"], "billing-api");
        assert_eq!(
            wire["message"],
            "~/work/acme/api is already in “billing-api”"
        );
        // A folder nested in another project's folder is allowed.
        check_folders_free(&["/home/u/work/acme/api/v2".into()], &projects, None, None).unwrap();
        // A project keeps its own folders on update.
        check_folders_free(
            &["/home/u/work/acme/api".into()],
            &projects,
            Some("prj_billing"),
            None,
        )
        .unwrap();
    }

    // Prevents: the pin of one family lost with another's, Claude Code's
    // written where released clients don't look, or a stored field this
    // harness can't read taken for a project's end.
    #[test]
    fn each_family_keeps_its_own_account() {
        let patch = |value: Value| {
            validate_accounts(&serde_json::from_value(value).unwrap()).map_err(|e| e.to_string())
        };
        let pinned = |id: &str| json!({ "mode": "pinned", "account_id": id });
        let two = patch(json!({ "codex": pinned("work"), "acme": pinned("team") })).unwrap();
        let stored = with_accounts(&Value::Null, two);
        let one = patch(json!({ "codex": { "mode": "global" } })).unwrap();
        let stored = with_accounts(&stored, one);
        assert_eq!(stored, json!({ "acme": pinned("team") }));
        let last = patch(json!({ "acme": { "mode": "global" } })).unwrap();
        assert_eq!(with_accounts(&stored, last), Value::Null);
        for refused in [
            json!({ "claude-code": pinned("work") }),
            json!({ "Codex ": pinned("work") }),
            json!({ "codex": { "mode": "pinned" } }),
        ] {
            assert!(patch(refused).unwrap_err().contains("invalid_account"));
        }

        let mut project = project("p", "p", &["/w"]);
        assert_eq!(json!(project).get("accounts"), None);
        project.accounts = json!("later");
        let read: Project = serde_json::from_value(json!(project)).unwrap();
        assert_eq!(read, project);
        assert_eq!(crate::accounts::pinned_in(&read, "codex"), None);
    }

    #[test]
    fn an_account_is_the_global_or_one_pinned_account() {
        assert_eq!(
            validate_account(&json!({ "mode": "global", "stray": 1 })).unwrap(),
            json!({ "mode": "global" })
        );
        assert_eq!(
            validate_account(&json!({ "mode": "pinned", "account_id": " work " })).unwrap(),
            json!({ "mode": "pinned", "account_id": "work" })
        );
        for bad in [
            json!({ "mode": "pinned" }),
            json!({ "mode": "pinned", "account_id": "" }),
            json!({ "mode": "pinned", "account_id": 7 }),
            json!({ "mode": "follow" }),
            json!({}),
            json!("global"),
        ] {
            let error = validate_account(&bad).unwrap_err();
            let wire: Value = serde_json::from_str(&error.to_string()).unwrap();
            assert_eq!(wire["code"], "invalid_account", "{bad}");
            assert_eq!(
                wire["message"],
                "Choose the global account, or one account to pin the project to."
            );
        }
    }

    #[tokio::test]
    async fn create_and_update_store_a_valid_account_and_refuse_another() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("projects.json");
        let file_str = file.to_str().unwrap();
        let store = ProjectsStore::default();
        let pinned = json!({ "mode": "pinned", "account_id": "personal" });
        let created = store
            .create(
                file_str,
                NewProject {
                    name: "acme".into(),
                    color: "teal".into(),
                    folders: vec!["/w/acme".into()],
                    account: Some(pinned.clone()),
                    autocompact: None,
                    skip_permissions: None,
                    worktree: None,
                    scripts: None,
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(created.project.account, pinned);
        let refused = store
            .create(
                file_str,
                NewProject {
                    name: "other".into(),
                    color: "teal".into(),
                    folders: vec!["/w/other".into()],
                    account: Some(json!({ "mode": "pinned" })),
                    autocompact: None,
                    skip_permissions: None,
                    worktree: None,
                    scripts: None,
                },
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(refused.rejected_code().as_deref(), Some("invalid_account"));

        let updated = store
            .update(
                file_str,
                &created.project.id,
                ProjectPatch {
                    account: Some(json!({ "mode": "global" })),
                    ..ProjectPatch::default()
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(updated.project.account, json!({ "mode": "global" }));
        let refused = store
            .update(
                file_str,
                &created.project.id,
                ProjectPatch {
                    account: Some(json!([])),
                    ..ProjectPatch::default()
                },
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(refused.rejected_code().as_deref(), Some("invalid_account"));
    }

    #[test]
    fn ulids_are_26_crockford_characters_in_time_order() {
        let early = ulid(1_000);
        let late = ulid(2_000);
        assert_eq!(early.len(), 26);
        assert!(early.chars().all(|c| CROCKFORD.contains(&(c as u8))));
        assert!(early < late);
        assert!(new_id().starts_with("prj_"));
        assert_ne!(new_id(), new_id());
    }

    #[tokio::test]
    async fn the_store_bumps_its_revision_and_keeps_unknown_fields() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("data/harness-projects.json");
        let file_str = file.to_str().unwrap();
        let store = ProjectsStore::default();
        let created = store
            .create(
                file_str,
                NewProject {
                    name: " acme-web ".into(),
                    color: "teal".into(),
                    folders: vec!["/w/acme/web".into(), "/w/acme/api/".into()],
                    account: None,
                    autocompact: None,
                    skip_permissions: None,
                    worktree: None,
                    scripts: None,
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(created.revision, 1);
        assert_eq!(created.project.name, "acme-web");
        assert_eq!(created.project.account, json!({ "mode": "global" }));
        assert_eq!(created.project.autocompact, json!({ "mode": "inherit" }));
        assert_eq!(created.added_folders.len(), 2);

        // A later phase's fields, in the project and in the document.
        let mut raw: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        raw["projects"][0]["autocompact"] = json!({ "mode": "tokens", "tokens": 160000 });
        raw["projects"][0]["future_field"] = json!({ "kept": true });
        raw["future_doc_field"] = json!(7);
        std::fs::write(&file, serde_json::to_vec(&raw).unwrap()).unwrap();

        let updated = store
            .update(
                file_str,
                &created.project.id,
                ProjectPatch {
                    name: Some("acme".into()),
                    folders: Some(vec!["/w/acme/web".into(), "/w/acme/infra".into()]),
                    ..ProjectPatch::default()
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(updated.revision, 2);
        assert_eq!(updated.added_folders, vec!["/w/acme/infra".to_string()]);
        assert_eq!(updated.project.color, "teal", "an update is a patch");
        let raw: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(raw["version"], 2);
        assert_eq!(raw["revision"], 2);
        assert_eq!(raw["future_doc_field"], 7);
        assert_eq!(raw["projects"][0]["future_field"], json!({ "kept": true }));
        assert_eq!(
            raw["projects"][0]["autocompact"],
            json!({ "mode": "tokens", "tokens": 160000 })
        );

        // A no-op update keeps the revision.
        let same = store
            .update(file_str, &created.project.id, ProjectPatch::default(), None)
            .await
            .unwrap();
        assert_eq!(same.revision, 2);

        let missing = store
            .update(file_str, "prj_missing", ProjectPatch::default(), None)
            .await
            .unwrap_err();
        assert_eq!(missing.rejected_code().as_deref(), Some("not_found"));

        let deleted = store.delete(file_str, &created.project.id).await.unwrap();
        assert_eq!(deleted.revision, 3);
        assert!(deleted.projects.is_empty());
        assert_eq!(store.list(file_str).await.unwrap().revision, 3);
    }

    /// Phase 3 (D167): create takes `autocompact` (it used to write the
    /// default whatever was sent) and both writes refuse a bad one with
    /// typed codes.
    #[tokio::test]
    async fn create_and_update_check_the_autocompact_setting() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("harness-projects.json");
        let file_str = file.to_str().unwrap();
        let store = ProjectsStore::default();
        let input = |name: &str, folder: &str, autocompact: Option<Value>| NewProject {
            name: name.into(),
            color: "teal".into(),
            folders: vec![folder.into()],
            account: None,
            autocompact,
            skip_permissions: None,
            worktree: None,
            scripts: None,
        };
        let created = store
            .create(
                file_str,
                input(
                    "acme-web",
                    "/w/acme",
                    Some(json!({ "mode": "tokens", "tokens": 160_000 })),
                ),
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            created.project.autocompact,
            json!({ "mode": "tokens", "tokens": 160_000 })
        );
        for (value, code) in [
            (json!({ "mode": "tokens" }), "bad_setting"),
            (json!({ "mode": "sometimes" }), "bad_setting"),
            (json!("off"), "bad_setting"),
            (json!({ "mode": "tokens", "tokens": 10_000 }), "bad_tokens"),
            (
                json!({ "mode": "tokens", "tokens": 3_000_000 }),
                "bad_tokens",
            ),
            (json!({ "mode": "off", "tokens": 10_000 }), "bad_tokens"),
        ] {
            let refused = store
                .create(
                    file_str,
                    input("other", "/w/other", Some(value.clone())),
                    None,
                )
                .await
                .unwrap_err();
            assert_eq!(refused.rejected_code().as_deref(), Some(code), "{value}");
            let refused = store
                .update(
                    file_str,
                    &created.project.id,
                    ProjectPatch {
                        autocompact: Some(value.clone()),
                        ..ProjectPatch::default()
                    },
                    None,
                )
                .await
                .unwrap_err();
            assert_eq!(refused.rejected_code().as_deref(), Some(code), "{value}");
        }
        // Nothing refused was written.
        assert_eq!(store.list(file_str).await.unwrap().revision, 1);
        // Off keeps its size, inert (the size the switch comes back to).
        let off = store
            .update(
                file_str,
                &created.project.id,
                ProjectPatch {
                    autocompact: Some(json!({ "mode": "off", "tokens": 160_000 })),
                    ..ProjectPatch::default()
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            off.project.autocompact,
            json!({ "mode": "off", "tokens": 160_000 })
        );
        // Clearing the project's value sends `{mode: "inherit"}`.
        let cleared = store
            .update(
                file_str,
                &created.project.id,
                ProjectPatch {
                    autocompact: Some(json!({ "mode": "inherit" })),
                    ..ProjectPatch::default()
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(cleared.project.autocompact, json!({ "mode": "inherit" }));
        let inherit = store
            .create(file_str, input("plain", "/w/plain", None), None)
            .await
            .unwrap();
        assert_eq!(inherit.project.autocompact, json!({ "mode": "inherit" }));
    }

    /// claude-code-skip-permissions §2: create and update take
    /// `skip_permissions`, refuse any other shape with `bad_setting`
    /// (`field: "skip_permissions"`), an update without it keeps it, and
    /// `list` carries it on every project, a record stored before it
    /// included.
    #[tokio::test]
    async fn create_update_and_list_carry_the_skip_permissions_setting() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("harness-projects.json");
        let file_str = file.to_str().unwrap();
        let store = ProjectsStore::default();
        let input = |name: &str, folder: &str, skip_permissions: Option<Value>| NewProject {
            name: name.into(),
            color: "teal".into(),
            folders: vec![folder.into()],
            account: None,
            autocompact: None,
            skip_permissions,
            worktree: None,
            scripts: None,
        };
        let plain = store
            .create(file_str, input("plain", "/w/plain", None), None)
            .await
            .unwrap();
        assert_eq!(plain.project.skip_permissions, json!({ "mode": "inherit" }));
        let skips = store
            .create(
                file_str,
                input("acme-web", "/w/acme", Some(json!({ "mode": "on" }))),
                None,
            )
            .await
            .unwrap();
        assert_eq!(skips.project.skip_permissions, json!({ "mode": "on" }));

        let field = |error: &HarnessError| -> Option<String> {
            let HarnessError::Rejected(wire) = error else {
                return None;
            };
            serde_json::from_str::<Value>(wire).ok()?["field"]
                .as_str()
                .map(str::to_string)
        };
        for bad in [
            json!({ "mode": "always" }),
            json!({ "mode": true }),
            json!({ "mode": "on", "until": 5 }),
            json!({}),
            json!("on"),
            json!(true),
            json!([]),
        ] {
            let refused = store
                .create(
                    file_str,
                    input("other", "/w/other", Some(bad.clone())),
                    None,
                )
                .await
                .unwrap_err();
            assert_eq!(
                refused.rejected_code().as_deref(),
                Some("bad_setting"),
                "{bad}"
            );
            assert_eq!(
                field(&refused).as_deref(),
                Some("skip_permissions"),
                "{bad}"
            );
            let refused = store
                .update(
                    file_str,
                    &skips.project.id,
                    ProjectPatch {
                        skip_permissions: Some(bad.clone()),
                        ..ProjectPatch::default()
                    },
                    None,
                )
                .await
                .unwrap_err();
            assert_eq!(
                refused.rejected_code().as_deref(),
                Some("bad_setting"),
                "{bad}"
            );
            assert_eq!(
                field(&refused).as_deref(),
                Some("skip_permissions"),
                "{bad}"
            );
        }
        // Nothing refused was written.
        assert_eq!(store.list(file_str).await.unwrap().revision, 2);

        // An update without the key keeps it.
        let renamed = store
            .update(
                file_str,
                &skips.project.id,
                ProjectPatch {
                    name: Some("acme".into()),
                    ..ProjectPatch::default()
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(renamed.project.skip_permissions, json!({ "mode": "on" }));
        let asks = store
            .update(
                file_str,
                &skips.project.id,
                ProjectPatch {
                    skip_permissions: Some(json!({ "mode": "off" })),
                    ..ProjectPatch::default()
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(asks.project.skip_permissions, json!({ "mode": "off" }));
        assert_eq!(asks.revision, 4);
        // The same value again is a no-op.
        let same = store
            .update(
                file_str,
                &skips.project.id,
                ProjectPatch {
                    skip_permissions: Some(json!({ "mode": "off" })),
                    ..ProjectPatch::default()
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(same.revision, 4);

        // A record stored before this feature reads as inherit, and the
        // value is written on the record from then on.
        let mut raw: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        raw["projects"][0]
            .as_object_mut()
            .unwrap()
            .remove("skip_permissions");
        std::fs::write(&file, serde_json::to_vec(&raw).unwrap()).unwrap();
        let listed = store.list(file_str).await.unwrap();
        let by_id = |id: &str| {
            listed
                .projects
                .iter()
                .find(|project| project.id == id)
                .unwrap()
                .skip_permissions
                .clone()
        };
        assert_eq!(by_id(&plain.project.id), json!({ "mode": "inherit" }));
        assert_eq!(by_id(&skips.project.id), json!({ "mode": "off" }));
        let wire = serde_json::to_value(&listed.projects).unwrap();
        assert!(
            wire.as_array()
                .unwrap()
                .iter()
                .all(|project| project["skip_permissions"]["mode"].is_string()),
            "{wire}"
        );
        let back_to_default = store
            .update(
                file_str,
                &skips.project.id,
                ProjectPatch {
                    skip_permissions: Some(json!({ "mode": "inherit" })),
                    ..ProjectPatch::default()
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            back_to_default.project.skip_permissions,
            json!({ "mode": "inherit" })
        );
    }

    /// A record from before reads as inherit without scripts, and an update
    /// that names neither keeps both.
    #[tokio::test]
    async fn the_worktree_default_and_the_scripts_stay_until_they_are_sent() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("harness-projects.json");
        let file_str = file.to_str().unwrap();
        let store = ProjectsStore::default();
        let input = NewProject {
            name: "acme".into(),
            color: "teal".into(),
            folders: vec!["/w/acme".into()],
            account: None,
            autocompact: None,
            skip_permissions: None,
            worktree: None,
            scripts: None,
        };
        let id = store
            .create(file_str, input, None)
            .await
            .unwrap()
            .project
            .id;
        let mut raw: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        raw["projects"][0]
            .as_object_mut()
            .unwrap()
            .remove("worktree");
        std::fs::write(&file, serde_json::to_vec(&raw).unwrap()).unwrap();
        let old = store.list(file_str).await.unwrap().projects.remove(0);
        assert_eq!(old.worktree, json!({ "mode": "inherit" }));
        assert!(old.scripts.is_empty());

        let setup = json!({ "id": "setup", "name": "Setup", "command": "make" });
        let set = ProjectPatch {
            worktree: Some(json!({ "mode": "on", "base": "dev" })),
            scripts: Some(vec![setup.clone()]),
            ..ProjectPatch::default()
        };
        store.update(file_str, &id, set, None).await.unwrap();
        let rename = ProjectPatch {
            name: Some("acme-web".into()),
            ..ProjectPatch::default()
        };
        let kept = store.update(file_str, &id, rename, None).await.unwrap();
        assert_eq!(
            kept.project.worktree,
            json!({ "mode": "on", "base": "dev" })
        );
        assert_eq!(kept.project.scripts, [setup]);
        let clear = ProjectPatch {
            scripts: Some(Vec::new()),
            ..ProjectPatch::default()
        };
        let cleared = store.update(file_str, &id, clear, None).await.unwrap();
        assert!(cleared.project.scripts.is_empty());
    }

    #[tokio::test]
    async fn a_folder_catalogue_not_moved_yet_reads_as_an_empty_store() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("harness-projects.json");
        std::fs::write(
            &file,
            r#"{"version":1,"projects":[{"path":"/w","name":"w","last_used_at":1}]}"#,
        )
        .unwrap();
        let document = ProjectsStore::default()
            .list(file.to_str().unwrap())
            .await
            .unwrap();
        assert_eq!(document.revision, 0);
        assert!(document.projects.is_empty());
    }
}
