//! `directory::kits::apply` — execute a reviewed plan.
//!
//! Order, so a failure never leaves files that disagree with the workers or
//! a lock that disagrees with the files:
//!
//! 1. Re-validate: the plan has not expired, the lock still holds the
//!    version the plan was made against, and every local file the plan
//!    looked at is unchanged (files an interrupted attempt already wrote
//!    count as expected). Anything else means the plan is stale and is built
//!    again instead of applied.
//! 2. `GET /k/…/download` — counts the download and returns the bodies,
//!    each checked against the sha the plan reviewed.
//! 3. Coding agents' skill folders: each one the apply deletes from is checked
//!    again under its marker lock, and this project is registered as a
//!    (pending) owner of each one it writes into. A failure puts the
//!    registrations back and stops here.
//! 4. Workers through Compose (`compose::add` with `{worker, version: range}`
//!    for added / moved / re-declared workers, `compose::remove` only for
//!    workers the caller ticked), followed through `compose::operation`. A
//!    failure stops here, before any file is written.
//! 5. Files, one atomic write (or delete) at a time, journaled in the plan
//!    record so a retry converges; coding agents' files are deleted a folder at
//!    a time under its marker lock.
//! 6. `kits.lock`, last; then the skill folders' markers are confirmed or
//!    released.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::claude::{self, SkillFolder};
use super::compose::{ComposeControl, OperationOutcome, wait_operation};
use super::lock::{KitsLock, LockedFile, LockedKit, local_sha, sha256_hex};
use super::merge::has_conflict_markers;
use super::origin::SourceKind;
use super::paths::InstallTarget;
use super::plan::{
    Change, Decision, FileKind, FileTarget, Issue, KitsEnv, Plan, PlanFile, PlanKind, WorkerAction,
};
use super::registry::KitRegistry;
use super::store::{self, ApplyProgress, ApplyStep, PlanRecord, StepState};
use crate::functions::agents::validate_agent_content;
use crate::functions::update::validate_skill_content;

/// A caller's choice for one file: a bare decision, or a decision with the
/// content to write (`merged` from the conflict editor).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum DecisionInput {
    Choice(Decision),
    Detailed {
        choice: Decision,
        #[serde(default)]
        content: Option<String>,
    },
}

impl DecisionInput {
    fn parts(&self) -> (Decision, Option<&str>) {
        match self {
            Self::Choice(d) => (*d, None),
            Self::Detailed { choice, content } => (*choice, content.as_deref()),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ApplyReport {
    pub plan_id: String,
    pub kind: Option<PlanKind>,
    pub kit: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub steps: Vec<ApplyStep>,
    pub files_written: Vec<String>,
    pub files_merged: Vec<String>,
    pub files_removed: Vec<String>,
    /// Files left as they are (kept, skipped, or mine).
    pub files_kept: Vec<String>,
    pub workers_added: Vec<String>,
    pub workers_updated: Vec<String>,
    pub workers_removed: Vec<String>,
    /// Agent profile ids this kit now provides.
    pub agents: Vec<String>,
    /// iii skill files changed (the coding agents' copies:
    /// `claude_skills_changed`, `agents_skills_changed`).
    pub skills_changed: bool,
    pub agents_changed: bool,
    pub lock_path: String,
    /// Claude Code skill folders written, updated or removed.
    #[serde(default)]
    pub claude_skills: Vec<String>,
    #[serde(default)]
    pub claude_skills_changed: bool,
    /// The absolute Claude Code skills folder; `null` when the target is off.
    #[serde(default)]
    pub claude_skills_folder: Option<String>,
    /// The same three for the folder the other coding agents read
    /// (`~/.agents/skills`).
    #[serde(default)]
    pub agents_skills: Vec<String>,
    #[serde(default)]
    pub agents_skills_changed: bool,
    #[serde(default)]
    pub agents_skills_folder: Option<String>,
    /// Coding agents' files the apply replaced while they held other content
    /// (someone else's skill, local edits): install path → the copy kept
    /// under `<project>/.iii/directory/claude-replaced/<plan_id>/`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub backups: BTreeMap<String, String>,
    /// What the apply did but could not finish cleanly, after the files and
    /// `kits.lock` were written (`claude_marker_not_updated`: a coding
    /// agent's skill folder's ownership marker could not be confirmed or released).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<Issue>,
}

#[derive(Debug)]
pub enum ApplyError {
    /// The plan no longer matches the project; build it again.
    Stale(String),
    /// A handler error (D-coded prose), with the steps reached so far.
    Failed(String),
}

impl From<String> for ApplyError {
    fn from(value: String) -> Self {
        Self::Failed(value)
    }
}

/// Timing for Compose polling; tests shrink it.
#[derive(Debug, Clone, Copy)]
pub struct ApplyTiming {
    pub poll: Duration,
    pub deadline: Duration,
}

impl Default for ApplyTiming {
    fn default() -> Self {
        Self {
            poll: Duration::from_millis(750),
            deadline: Duration::from_secs(15 * 60),
        }
    }
}

fn initial_steps(plan: &Plan) -> Vec<ApplyStep> {
    let workers = plan
        .workers
        .iter()
        .filter(|w| {
            matches!(
                w.action,
                WorkerAction::Add | WorkerAction::Update | WorkerAction::Redeclare
            )
        })
        .count();
    vec![
        ApplyStep {
            id: "workers".into(),
            label: if workers == 0 {
                "Workers".into()
            } else {
                format!("Workers ({workers})")
            },
            state: StepState::Pending,
            detail: None,
        },
        ApplyStep {
            id: "files".into(),
            label: format!("Files ({})", plan.files.len()),
            state: StepState::Pending,
            detail: None,
        },
        ApplyStep {
            id: "lock".into(),
            label: "kits.lock".into(),
            state: StepState::Pending,
            detail: None,
        },
    ]
}

fn set_step(progress: &mut ApplyProgress, id: &str, state: StepState, detail: Option<String>) {
    if let Some(step) = progress.steps.iter_mut().find(|s| s.id == id) {
        step.state = state;
        if detail.is_some() {
            step.detail = detail;
        }
    }
}

/// Step 1: is the plan still what the project looks like?
pub fn revalidate(
    env: &KitsEnv,
    record: &PlanRecord,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(), ApplyError> {
    let plan = &record.plan;
    if store::is_expired(plan, now) {
        return Err(ApplyError::Failed(format!(
            "D512 invalid_input: plan {} expired at {}. Next: call directory::download-kit kit={} to plan again.",
            plan.plan_id, plan.expires_at, plan.kit
        )));
    }
    let lock = env.read_lock()?;
    let installed = lock.kits.get(&plan.kit).map(|k| k.version.clone());
    match plan.kind {
        PlanKind::Install if installed.is_some() => {
            return Err(ApplyError::Stale(format!(
                "{} was installed after this plan was made",
                plan.kit
            )));
        }
        PlanKind::Update | PlanKind::Remove if installed != plan.from => {
            return Err(ApplyError::Stale(format!(
                "kits.lock now has {} {}, not {}",
                plan.kit,
                installed.as_deref().unwrap_or("not installed"),
                plan.from.as_deref().unwrap_or("?")
            )));
        }
        _ => {}
    }
    let written = record
        .progress
        .as_ref()
        .map(|p| p.written.clone())
        .unwrap_or_default();
    let targets = plan.targets();
    for target in FileTarget::ALL {
        let touched = plan
            .files
            .iter()
            .any(|f| FileTarget::of(&f.path) == Some(target));
        let root = env.target_root(target).map(|p| p.display().to_string());
        if touched && root != targets.get(target).folder {
            return Err(ApplyError::Stale(format!(
                "the skills folder of {} changed after the plan was made",
                target.readers()
            )));
        }
    }
    for file in &plan.files {
        // A file the plan can only keep (a blocked skill folder) is
        // never written or removed: whatever is on disk now is fine.
        if file.options == [Decision::Keep] {
            continue;
        }
        let root = FileTarget::of(&file.path).and_then(|t| env.target_root(t));
        let current = match (root, env.abs(&file.path)) {
            (Some(root), Some(abs)) => claude::read_sha(root, &abs).map_err(ApplyError::Stale)?,
            (_, abs) => abs.as_deref().and_then(local_sha),
        };
        if current == file.ours {
            continue;
        }
        let journaled = written.get(&file.path).map(|sha| {
            if sha.is_empty() {
                current.is_none()
            } else {
                current.as_deref() == Some(sha.as_str())
            }
        });
        if journaled == Some(true) {
            continue;
        }
        return Err(ApplyError::Stale(format!(
            "{} changed on disk after the plan was made",
            file.path
        )));
    }
    Ok(())
}

/// What will be done to each file: the decision and the bytes to write.
#[derive(Debug, Clone)]
struct FileAction {
    decision: Decision,
    write: Option<String>,
    delete: bool,
}

/// Step 1b: resolve and validate the caller's decisions.
fn resolve_decisions(
    record: &PlanRecord,
    decisions: &BTreeMap<String, DecisionInput>,
    bodies: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, FileAction>, String> {
    let plan = &record.plan;
    let mut problems = Vec::new();
    let decisions = expand_folder_keys(plan, decisions, &mut problems);
    let decisions = &decisions;
    for path in decisions.keys() {
        if !plan.files.iter().any(|f| &f.path == path) {
            problems.push(format!("{path} is not part of plan {}", plan.plan_id));
        }
    }
    let mut out = BTreeMap::new();
    for file in &plan.files {
        let input = decisions.get(&file.path).map(|d| d.parts());
        let (decision, content) = match input {
            Some((d, content)) => (d, content),
            None => match file.default {
                Some(d) => (d, None),
                None => {
                    problems.push(format!(
                        "{} needs a decision ({})",
                        file.path,
                        options_text(file)
                    ));
                    continue;
                }
            },
        };
        if !file.options.contains(&decision) {
            problems.push(format!(
                "{} cannot take {:?}; choose {}",
                file.path,
                decision_word(decision),
                options_text(file)
            ));
            continue;
        }
        let theirs = || {
            file.theirs
                .as_ref()
                .and_then(|sha| bodies.get(sha).cloned())
        };
        let action = match decision {
            Decision::Overwrite | Decision::Kit => FileAction {
                decision,
                write: theirs(),
                delete: false,
            },
            Decision::Merged => {
                let text = match content {
                    Some(text) => text.to_string(),
                    None => match record.contents.merged.get(&file.path) {
                        Some(text) if file.merge == Some(super::merge::MergeStatus::Clean) => {
                            text.clone()
                        }
                        _ => {
                            problems.push(format!(
                                "{} has conflicts: pass the resolved text as {{\"choice\": \"merged\", \"content\": …}}",
                                file.path
                            ));
                            continue;
                        }
                    },
                };
                if has_conflict_markers(&text) {
                    problems.push(format!("{} still has conflict markers", file.path));
                    continue;
                }
                if let Err(why) = check_merged(&file.path, &text) {
                    problems.push(format!(
                        "{}: the merged text would not load: {why}",
                        file.path
                    ));
                    continue;
                }
                FileAction {
                    decision,
                    write: Some(text),
                    delete: false,
                }
            }
            Decision::Remove => FileAction {
                decision,
                write: None,
                delete: true,
            },
            Decision::Keep | Decision::Mine => FileAction {
                decision,
                write: None,
                delete: false,
            },
        };
        if matches!(decision, Decision::Overwrite | Decision::Kit) && action.write.is_none() {
            problems.push(format!("{} has no downloaded content", file.path));
            continue;
        }
        out.insert(file.path.clone(), action);
    }
    // One decision per coding agent's skill folder: never half the kit's
    // files in someone else's folder.
    let mut folders: BTreeMap<SkillFolder, BTreeSet<&'static str>> = BTreeMap::new();
    for file in &plan.files {
        let (Some(skill), Some(action)) = (SkillFolder::of(&file.path), out.get(&file.path)) else {
            continue;
        };
        if file.options.contains(&Decision::Overwrite) && file.options.contains(&Decision::Keep) {
            folders
                .entry(skill)
                .or_default()
                .insert(decision_word(action.decision));
        }
    }
    for (skill, words) in folders {
        if words.len() > 1 {
            let key = skill.prefix();
            problems.push(format!(
                "every file of the skill folder {key} takes the same decision (got {}); \
                 decide the folder with the key \"{key}\"",
                words.into_iter().collect::<Vec<_>>().join(" and "),
            ));
        }
    }
    if problems.is_empty() {
        Ok(out)
    } else {
        Err(format!(
            "D513 invalid_input: {}. Next: call directory::kits::plan plan_id={} to see each file's options.",
            problems.join("; "),
            plan.plan_id
        ))
    }
}

/// The rules `directory::agents::update` and `directory::skills::update`
/// write by: a merged file they would refuse is one the next scan leaves out,
/// and the profile or skill would be gone. (A coding agent's copy has rules of
/// its own, which neither function knows.)
fn check_merged(path: &str, text: &str) -> Result<(), String> {
    match super::paths::classify_install_path(path) {
        Some(InstallTarget::Agent { id }) => {
            validate_agent_content(&id, text, std::path::Path::new(path)).map(|_| ())
        }
        Some(InstallTarget::Skill { .. }) => validate_skill_content(text),
        Some(InstallTarget::Native { .. }) | None => Ok(()),
    }
}

/// `claude-skills/<name>/` or `agents-skills/<name>/` (trailing slash)
/// decides every file of that skill folder; a per-file key for one of them
/// must agree.
fn expand_folder_keys(
    plan: &Plan,
    decisions: &BTreeMap<String, DecisionInput>,
    problems: &mut Vec<String>,
) -> BTreeMap<String, DecisionInput> {
    let mut out: BTreeMap<String, DecisionInput> = decisions
        .iter()
        .filter(|(k, _)| !is_folder_key(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for (key, input) in decisions.iter().filter(|(k, _)| is_folder_key(k)) {
        let files: Vec<&PlanFile> = plan
            .files
            .iter()
            .filter(|f| SkillFolder::of(&f.path).is_some_and(|skill| &skill.prefix() == key))
            .collect();
        if files.is_empty() {
            problems.push(format!("{key} is not part of plan {}", plan.plan_id));
            continue;
        }
        let choice = input.parts().0;
        // A file the version drops (`remove` / `keep`) is not part of an
        // overwrite of the folder: it keeps its own choice. Any other file
        // that cannot take the folder's choice fails validation below.
        let files: Vec<&PlanFile> = files
            .into_iter()
            .filter(|f| f.options.contains(&choice) || f.change != Change::Removed)
            .collect();
        if files.is_empty() {
            problems.push(format!(
                "{key} cannot take {:?}: no file of the folder offers it",
                decision_word(choice)
            ));
            continue;
        }
        for f in files {
            match out.get(&f.path) {
                Some(existing) if existing.parts().0 != input.parts().0 => problems.push(format!(
                    "{} has its own decision, which differs from {key}'s",
                    f.path
                )),
                Some(_) => {}
                None => {
                    out.insert(f.path.clone(), input.clone());
                }
            }
        }
    }
    out
}

fn is_folder_key(key: &str) -> bool {
    FileTarget::of(key).is_some_and(|t| key.ends_with('/') && key.len() > t.prefix().len() + 1)
}

fn decision_word(d: Decision) -> &'static str {
    match d {
        Decision::Overwrite => "overwrite",
        Decision::Keep => "keep",
        Decision::Kit => "kit",
        Decision::Mine => "mine",
        Decision::Merged => "merged",
        Decision::Remove => "remove",
    }
}

pub(super) fn options_text(file: &PlanFile) -> String {
    file.options
        .iter()
        .map(|d| decision_word(*d))
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Run a validated plan. `on_progress` sees every step transition.
#[allow(clippy::too_many_arguments)]
pub async fn apply_plan(
    env: &KitsEnv,
    registry: &dyn KitRegistry,
    compose: &dyn ComposeControl,
    mut record: PlanRecord,
    decisions: &BTreeMap<String, DecisionInput>,
    remove_workers: &[String],
    timing: ApplyTiming,
    on_progress: &(dyn Fn(&ApplyProgress) + Send + Sync),
) -> Result<ApplyReport, ApplyError> {
    let now = chrono::Utc::now();
    revalidate(env, &record, now)?;
    let plan = record.plan.clone();
    if let Some(block) = plan
        .blocking
        .iter()
        .find(|b| b.code != "compose_not_running")
    {
        return Err(ApplyError::Failed(format!(
            "D514 invalid_input: the plan is blocked: {}",
            block.message
        )));
    }
    if plan
        .blocking
        .iter()
        .any(|b| b.code == "compose_not_running")
    {
        // Compose may have come up since; a fresh plan says so.
        return Err(match compose.available().await {
            Ok(()) => ApplyError::Stale("the Compose daemon is running now".into()),
            Err(_) => ApplyError::Failed(format!(
                "D514 invalid_input: the plan is blocked: {}",
                plan.blocking[0].message
            )),
        });
    }
    let removable: BTreeSet<&str> = plan
        .workers
        .iter()
        .filter(|w| w.action == WorkerAction::Remove)
        .map(|w| w.name.as_str())
        .collect();
    if let Some(bad) = remove_workers
        .iter()
        .find(|w| !removable.contains(w.as_str()))
    {
        return Err(ApplyError::Failed(format!(
            "D513 invalid_input: worker {bad:?} is not one this plan can remove (only workers the kit no longer declares, or the kit's own on removal)."
        )));
    }

    // Decisions are checked against the bodies the plan reviewed before the
    // download, so a rejected apply never counts one.
    let actions = resolve_decisions(&record, decisions, &record.contents.blobs)?;

    // Step 2: the counted download.
    let mut bodies: BTreeMap<String, String> = BTreeMap::new();
    let mut downloaded: BTreeMap<String, String> = BTreeMap::new();
    if let Some(to) = &plan.to {
        let files = registry.download(&plan.kit, to, env.ci).await?;
        let (index, _) = super::plan::index_files(&plan.kit, &files, &plan.targets());
        for (path, (_, sha, _)) in index {
            downloaded.insert(path, sha);
        }
        for file in files.files {
            let sha = sha256_hex(file.content.as_bytes());
            bodies.insert(sha, file.content);
        }
        for file in &plan.files {
            if let Some(theirs) = &file.theirs
                && downloaded.get(&file.path) != Some(theirs)
            {
                return Err(ApplyError::Failed(format!(
                    "D516 integrity: the registry served different content for {} than the plan reviewed. \
                         Next: call directory::download-kit kit={} to review the current version.",
                    file.path, plan.kit
                )));
            }
        }
    }
    // The served bodies are the reviewed ones (checked above); write those.
    let actions: BTreeMap<String, FileAction> = actions
        .into_iter()
        .map(|(path, mut action)| {
            if matches!(action.decision, Decision::Overwrite | Decision::Kit) {
                let served = plan
                    .files
                    .iter()
                    .find(|f| f.path == path)
                    .and_then(|f| f.theirs.as_ref())
                    .and_then(|sha| bodies.get(sha));
                if let Some(text) = served {
                    action.write = Some(text.clone());
                }
            }
            (path, action)
        })
        .collect();

    // Before anything changes: check again every coding agent's skill folder
    // this apply deletes from, and record this project as an owner of every
    // folder it is about to write into. A folder whose ownership cannot be
    // recorded is never written.
    let claims = claim_claude_folders(env, &plan, &record.contents.claude_owners, &actions).await?;

    let mut progress = record.progress.clone().unwrap_or_default();
    if progress.steps.is_empty() {
        progress.steps = initial_steps(&plan);
    }
    progress.error = None;
    progress.started_at = Some(now.to_rfc3339());
    let mut report = ApplyReport {
        plan_id: plan.plan_id.clone(),
        kind: Some(plan.kind),
        kit: plan.kit.clone(),
        from: plan.from.clone(),
        to: plan.to.clone(),
        lock_path: env.lock_path.display().to_string(),
        claude_skills_folder: plan.claude_code.folder.clone(),
        agents_skills_folder: plan.agents_skills.folder.clone(),
        ..Default::default()
    };
    // Per skill folder: (install path, absolute path, sha256 the review saw).
    let mut claude_deletes: BTreeMap<
        SkillFolder,
        Vec<(String, std::path::PathBuf, Option<String>)>,
    > = BTreeMap::new();
    let claude_known_use =
        claude_deletes_known_use(&plan, &actions, &record.contents.claude_owners);
    let journaled_backups = record
        .progress
        .as_ref()
        .map(|p| p.backups.clone())
        .unwrap_or_default();
    let backup_root = env
        .plans_dir
        .parent()
        .unwrap_or(&env.plans_dir)
        .join("claude-replaced")
        .join(&plan.plan_id);
    let mut claude_changed: BTreeSet<SkillFolder> = BTreeSet::new();

    // Step 3: workers.
    let to_add: Vec<Value> = plan
        .workers
        .iter()
        .filter(|w| {
            matches!(
                w.action,
                WorkerAction::Add | WorkerAction::Update | WorkerAction::Redeclare
            )
        })
        .filter_map(|w| {
            w.range
                .as_ref()
                .map(|range| json!({ "worker": w.name, "version": range }))
        })
        .collect();
    let to_remove: Vec<String> = plan
        .workers
        .iter()
        .filter(|w| remove_workers.contains(&w.name))
        .map(|w| w.container.clone().unwrap_or_else(|| w.name.clone()))
        .collect();
    if to_add.is_empty() && to_remove.is_empty() {
        set_step(
            &mut progress,
            "workers",
            StepState::Skipped,
            Some("no worker changes".into()),
        );
    } else {
        set_step(&mut progress, "workers", StepState::Running, None);
        save_progress(env, &mut record, &progress, on_progress);
        let result = run_workers(
            compose,
            &to_add,
            &to_remove,
            &plan,
            timing,
            &mut progress,
            &mut record,
            env,
            on_progress,
        )
        .await;
        if let Err(e) = result {
            set_step(&mut progress, "workers", StepState::Failed, Some(e.clone()));
            progress.error = Some(e.clone());
            save_progress(env, &mut record, &progress, on_progress);
            undo_claims(env, &plan, &claims).await;
            return Err(ApplyError::Failed(e));
        }
        for w in &plan.workers {
            match w.action {
                WorkerAction::Add => report.workers_added.push(w.name.clone()),
                WorkerAction::Update | WorkerAction::Redeclare => {
                    report.workers_updated.push(w.name.clone())
                }
                _ => {}
            }
        }
        report.workers_removed = remove_workers.to_vec();
        set_step(&mut progress, "workers", StepState::Done, None);
    }
    save_progress(env, &mut record, &progress, on_progress);

    // Step 4: files.
    set_step(&mut progress, "files", StepState::Running, None);
    save_progress(env, &mut record, &progress, on_progress);
    let total = plan.files.len();
    for (i, file) in plan.files.iter().enumerate() {
        let action = &actions[&file.path];
        let abs = env
            .abs(&file.path)
            .ok_or_else(|| ApplyError::Failed(format!("invalid install path {}", file.path)))?;
        let skill = SkillFolder::of(&file.path);
        let claude_root = skill.as_ref().and_then(|s| env.target_root(s.target));
        let mut kept_after_all = false;
        if let Some(text) = &action.write {
            let journaled = progress.written.get(&file.path).map(String::as_str);
            let written = match claude_root {
                Some(root) => if record.auto {
                    write_unreviewed(root, &abs, file, journaled, text)
                } else {
                    write_claude_file(root, &abs, file, &plan.kit, text, &backup_root)
                }
                .map(|done| match done {
                    // An earlier attempt of this plan wrote it: its copy
                    // (if it made one) is the one journaled.
                    ClaudeWrite::Resumed => {
                        if let Some(copy) = journaled_backups.get(&file.path) {
                            report.backups.insert(file.path.clone(), copy.clone());
                        }
                    }
                    // This attempt replaced it: the journal records what
                    // this replacement replaced (a copy, or none), so a
                    // retry reports that and not an earlier attempt's.
                    ClaudeWrite::Replaced(Some(copy)) => {
                        progress.backups.insert(file.path.clone(), copy.clone());
                        report.backups.insert(file.path.clone(), copy);
                    }
                    ClaudeWrite::Replaced(None) => {
                        progress.backups.remove(&file.path);
                    }
                }),
                None => write_project_file(&abs, file, journaled, text),
            };
            if let Err(e) = written {
                set_step(&mut progress, "files", StepState::Failed, Some(e.clone()));
                progress.error = Some(e.clone());
                save_progress(env, &mut record, &progress, on_progress);
                return Err(ApplyError::Failed(e));
            }
            progress
                .written
                .insert(file.path.clone(), sha256_hex(text.as_bytes()));
            if action.decision == Decision::Merged {
                report.files_merged.push(file.path.clone());
            } else {
                report.files_written.push(file.path.clone());
            }
        } else if action.delete
            && let (Some(_), Some(skill)) = (claude_root, &skill)
        {
            // Deleted below, a folder at a time, under its marker lock.
            claude_deletes.entry(skill.clone()).or_default().push((
                file.path.clone(),
                abs,
                file.ours.clone(),
            ));
        } else if action.delete {
            let seen = still_to_delete(&progress, &file.path, file.ours.as_ref());
            match remove_project_file(&abs, &file.path, seen) {
                Ok(None) => {
                    prune_empty_dirs(&abs, &env.skills_folder);
                    progress.written.insert(file.path.clone(), String::new());
                    report.files_removed.push(file.path.clone());
                }
                Ok(Some(seen)) => {
                    kept_after_all = true;
                    keep_edited(&mut progress, &mut report, &file.path, seen, &plan.kit);
                }
                Err(e) => {
                    set_step(&mut progress, "files", StepState::Failed, Some(e.clone()));
                    progress.error = Some(e.clone());
                    save_progress(env, &mut record, &progress, on_progress);
                    return Err(ApplyError::Failed(e));
                }
            }
        } else {
            report.files_kept.push(file.path.clone());
        }
        let deferred = action.delete && claude_root.is_some();
        if action.write.is_some() || (action.delete && !deferred && !kept_after_all) {
            match (file.kind, skill) {
                (_, Some(skill)) => {
                    claude_changed.insert(skill);
                }
                (FileKind::Agent, None) => report.agents_changed = true,
                (FileKind::Skill, None) => report.skills_changed = true,
            }
        }
        set_step(
            &mut progress,
            "files",
            StepState::Running,
            Some(format!("{}/{total}", i + 1)),
        );
        if (i + 1) % 10 == 0 || i + 1 == total {
            save_progress(env, &mut record, &progress, on_progress);
        }
    }
    // Coding agents' files are deleted a folder at a time, holding the folder's
    // marker lock, and only when nobody the plan did not know about uses the
    // folder now: otherwise they stay (a warning says why). A file whose
    // bytes changed since the review stays too.
    for (skill, files) in &claude_deletes {
        let Some(root) = env.target_root(skill.target) else {
            continue;
        };
        let reviewed: Vec<(std::path::PathBuf, Option<String>)> = files
            .iter()
            .map(|(path, abs, ours)| {
                let seen = still_to_delete(&progress, path, ours.as_ref());
                (abs.clone(), seen.cloned())
            })
            .collect();
        let no_use = claude::KnownUse::new();
        let known_use = claude_known_use.get(skill).unwrap_or(&no_use);
        let mut done = claude::Removal::default();
        let removed = with_marker_retry(|| {
            claude::remove_files_if_unused(
                root,
                skill,
                &plan.kit,
                &env.lock_path,
                record.contents.claude_owners.get(&skill.prefix()),
                &reviewed,
                known_use,
                &mut done,
            )
        })
        .await;
        // Journal every deletion that happened, even when a later one
        // failed: a retry of this plan then resumes instead of finding
        // the files gone and calling the plan stale.
        let path_of = |abs: &std::path::PathBuf| {
            files
                .iter()
                .find(|(_, a, _)| a == abs)
                .map(|(p, ..)| p.clone())
        };
        for path in done.removed.iter().filter_map(path_of) {
            progress.written.insert(path.clone(), String::new());
            report.files_removed.push(path);
        }
        if !done.removed.is_empty() {
            claude_changed.insert(skill.clone());
        }
        for (abs, seen) in &done.changed {
            let Some(path) = path_of(abs) else {
                continue;
            };
            keep_edited(
                &mut progress,
                &mut report,
                &path,
                seen.clone(),
                "this project",
            );
        }
        let kept_why = match removed {
            Ok(None) => None,
            Ok(Some(why)) => Some(why),
            Err(claude::MarkerFail::Busy(m) | claude::MarkerFail::Changed(m)) => Some(m),
            Err(claude::MarkerFail::Io(e)) => {
                set_step(&mut progress, "files", StepState::Failed, Some(e.clone()));
                progress.error = Some(e.clone());
                save_progress(env, &mut record, &progress, on_progress);
                return Err(ApplyError::Failed(e));
            }
        };
        if let Some(why) = kept_why {
            report
                .files_kept
                .extend(files.iter().map(|(p, ..)| p.clone()));
            report.warnings.push(Issue {
                code: "claude_skill_shared_remove".into(),
                path: Some(skill.prefix()),
                message: format!(
                    "{} was kept: {why}. That changed after the plan was made, so its files \
                     stay where they are and this project no longer manages them.",
                    plan.targets().display_folder(skill)
                ),
            });
        }
    }
    for skill in claude_changed {
        match skill.target {
            FileTarget::ClaudeCode => report.claude_skills.push(skill.name),
            FileTarget::AgentsSkills => report.agents_skills.push(skill.name),
        }
    }
    report.claude_skills_changed = !report.claude_skills.is_empty();
    report.agents_skills_changed = !report.agents_skills.is_empty();
    let changed =
        report.files_written.len() + report.files_merged.len() + report.files_removed.len();
    set_step(
        &mut progress,
        "files",
        StepState::Done,
        Some(format!(
            "{changed} changed, {} kept",
            report.files_kept.len()
        )),
    );
    save_progress(env, &mut record, &progress, on_progress);

    // Step 5: kits.lock, last.
    set_step(&mut progress, "lock", StepState::Running, None);
    let mut lock = env.read_lock()?;
    let previous = lock.kits.get(&plan.kit).cloned();
    match plan.kind {
        PlanKind::Remove => {
            lock.kits.remove(&plan.kit);
            // It would come back on the next start otherwise.
            if plan.kit == super::auto::BASE_KIT && !lock.removed.contains(&plan.kit) {
                lock.removed.push(plan.kit.clone());
            }
        }
        PlanKind::Install | PlanKind::Update => {
            let entry = next_lock_entry(&plan, previous.as_ref(), &actions, &downloaded, now);
            report.agents = entry
                .files
                .iter()
                .filter(|(_, f)| !f.skipped)
                .filter_map(|(p, _)| super::paths::agent_id_for_path(p))
                .collect();
            lock.kits.insert(plan.kit.clone(), entry);
            lock.removed.retain(|kit| kit != &plan.kit);
            // A path this kit took over from another kit is skipped there.
            for file in &plan.files {
                let Some(c) = &file.collision else { continue };
                if c.owner != SourceKind::Kit
                    || c.kit.as_deref() == Some(plan.kit.as_str())
                    || actions[&file.path].decision != Decision::Overwrite
                {
                    continue;
                }
                if let Some(other) = c.kit.as_ref().and_then(|k| lock.kits.get_mut(k))
                    && let Some(f) = other.files.get_mut(&file.path)
                {
                    f.skipped = true;
                }
            }
        }
    }
    if let Err(e) = lock.write(&env.lock_path) {
        set_step(&mut progress, "lock", StepState::Failed, Some(e.clone()));
        progress.error = Some(e.clone());
        save_progress(env, &mut record, &progress, on_progress);
        return Err(ApplyError::Failed(e));
    }
    set_step(&mut progress, "lock", StepState::Done, None);
    let warnings = update_claude_markers(
        env,
        &plan,
        previous.as_ref(),
        lock.kits.get(&plan.kit),
        &claims.registered,
    )
    .await;
    report.warnings.extend(warnings);
    on_progress(&progress);
    report.steps = progress.steps.clone();
    let _ = store::delete(&env.plans_dir, &plan.plan_id);
    Ok(report)
}

#[allow(clippy::too_many_arguments)]
async fn run_workers(
    compose: &dyn ComposeControl,
    to_add: &[Value],
    to_remove: &[String],
    plan: &Plan,
    timing: ApplyTiming,
    progress: &mut ApplyProgress,
    record: &mut PlanRecord,
    env: &KitsEnv,
    on_progress: &(dyn Fn(&ApplyProgress) + Send + Sync),
) -> Result<(), String> {
    compose.available().await.map_err(|e| {
        format!(
            "D514 compose_not_running: the Compose daemon did not answer ({e}). Start the project \
             with `iii compose --up` and retry the apply."
        )
    })?;
    let suffix = plan.plan_id.trim_start_matches("kp_");
    if !to_add.is_empty() {
        let names: Vec<String> = to_add
            .iter()
            .map(|w| {
                format!(
                    "{}@{}",
                    w["worker"].as_str().unwrap_or("?"),
                    w["version"].as_str().unwrap_or("?")
                )
            })
            .collect();
        set_step(
            progress,
            "workers",
            StepState::Running,
            Some(format!("compose::add {}", names.join(", "))),
        );
        save_progress(env, record, progress, on_progress);
        let op = format!(
            "kits-add-{suffix}-{}",
            uuid::Uuid::new_v4()
                .simple()
                .to_string()
                .get(..8)
                .unwrap_or("0")
        );
        let op = compose
            .add(to_add.to_vec(), &op)
            .await
            .map_err(|e| format!("D515 compose_error: compose::add failed: {e}"))?;
        let header = format!("compose::add {}", names.join(", "));
        let mut last = String::new();
        let outcome = wait_operation(compose, &op, timing.poll, timing.deadline, |detail| {
            last = detail.to_string();
        })
        .await?;
        if !last.is_empty() {
            set_step(
                progress,
                "workers",
                StepState::Running,
                Some(format!("{header} — {last}")),
            );
            save_progress(env, record, progress, on_progress);
        }
        if let OperationOutcome::Failed(detail) = outcome {
            return Err(format!(
                "D515 compose_error: compose::add did not finish: {detail}. Nothing was written; \
                 fix the worker and retry the apply."
            ));
        }
    }
    if !to_remove.is_empty() {
        set_step(
            progress,
            "workers",
            StepState::Running,
            Some(format!("compose::remove {}", to_remove.join(", "))),
        );
        save_progress(env, record, progress, on_progress);
        let op = format!("kits-remove-{suffix}");
        let op = compose
            .remove(to_remove.to_vec(), &op)
            .await
            .map_err(|e| format!("D515 compose_error: compose::remove failed: {e}"))?;
        let outcome = wait_operation(compose, &op, timing.poll, timing.deadline, |_| {}).await?;
        if let OperationOutcome::Failed(detail) = outcome {
            return Err(format!(
                "D515 compose_error: compose::remove did not finish: {detail}"
            ));
        }
    }
    Ok(())
}

fn save_progress(
    env: &KitsEnv,
    record: &mut PlanRecord,
    progress: &ApplyProgress,
    on_progress: &(dyn Fn(&ApplyProgress) + Send + Sync),
) {
    record.progress = Some(progress.clone());
    if let Err(e) = store::save(&env.plans_dir, record) {
        tracing::warn!(error = %e, "could not journal kit apply progress");
    }
    on_progress(progress);
}

/// The kit's lock entry after this apply.
fn next_lock_entry(
    plan: &Plan,
    previous: Option<&LockedKit>,
    actions: &BTreeMap<String, FileAction>,
    downloaded: &BTreeMap<String, String>,
    now: chrono::DateTime<chrono::Utc>,
) -> LockedKit {
    let mut files = BTreeMap::new();
    for (path, sha) in downloaded {
        let entry = match plan.files.iter().find(|f| &f.path == path) {
            Some(file) => {
                if file.change == Change::Removed {
                    continue;
                }
                let skipped = matches!(actions[path].decision, Decision::Keep);
                LockedFile {
                    sha256: sha.clone(),
                    skipped,
                }
            }
            // Unchanged by this update: carry the entry (and any skip) over.
            None => previous
                .and_then(|p| p.files.get(path).cloned())
                .unwrap_or(LockedFile {
                    sha256: sha.clone(),
                    skipped: false,
                }),
        };
        files.insert(path.clone(), entry);
    }
    // With a coding agents' target off, this project's entries in it are
    // carried over untouched.
    let targets = plan.targets();
    for (path, entry) in previous.iter().flat_map(|p| &p.files) {
        if !targets.covers(path) {
            files.entry(path.clone()).or_insert_with(|| entry.clone());
        }
    }
    let workers = plan
        .workers
        .iter()
        .filter_map(|w| w.range.as_ref().map(|r| (w.name.clone(), r.clone())))
        .collect();
    LockedKit {
        requested: plan.requested.clone(),
        version: plan.to.clone().unwrap_or_default(),
        installed_at: now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        workers,
        files,
        ignored_versions: previous
            .map(|p| p.ignored_versions.clone())
            .unwrap_or_default(),
    }
}

/// Does `now` (the sha256 on disk, `None`: no file) hold what the plan saw,
/// what an earlier attempt of it left (`journaled`), or `text` already?
fn unchanged(
    file: &PlanFile,
    now: Option<&str>,
    journaled: Option<&str>,
    text: &str,
) -> Result<(), String> {
    let journaled = journaled.is_some_and(|sha| now.unwrap_or_default() == sha);
    if now == file.ours.as_deref() || journaled || now == Some(&sha256_hex(text.as_bytes())) {
        return Ok(());
    }
    Err(left_alone(file))
}

fn left_alone(file: &PlanFile) -> String {
    format!(
        "{} changed on disk after the plan was made; it was left as it is",
        file.path
    )
}

/// Write a file of the project, only over what the plan saw there: a file
/// that was absent is created only if it still is, and one that changed or
/// cannot be read is left as it is.
fn write_project_file(
    abs: &std::path::Path,
    file: &PlanFile,
    journaled: Option<&str>,
    text: &str,
) -> Result<(), String> {
    let _writes = crate::sources::lock_agent_writes();
    let now = match std::fs::read(abs) {
        Ok(bytes) => Some(sha256_hex(&bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(format!(
                "{} cannot be read ({e}), so it was not replaced",
                file.path
            ));
        }
    };
    unchanged(file, now.as_deref(), journaled, text)?;
    if now.as_deref() == Some(&sha256_hex(text.as_bytes())) {
        return Ok(()); // already there: writing it again could only undo an edit
    }
    if now.is_some() {
        return crate::sources::write_file_atomic(abs, text.as_bytes());
    }
    if crate::sources::create_file_atomic(abs, text.as_bytes())? {
        return Ok(());
    }
    Err(left_alone(file))
}

/// The bytes (sha256) a file may be deleted with: those the plan saw. None
/// once an earlier attempt of this plan has deleted it, or kept it: what is
/// there now is what somebody wrote or put back since.
fn still_to_delete<'a>(
    progress: &ApplyProgress,
    path: &str,
    ours: Option<&'a String>,
) -> Option<&'a String> {
    ours.filter(|_| !progress.written.contains_key(path))
}

/// Delete a file of the project, only while it holds `seen`: the workers'
/// step before this one can take minutes. `Some(sha256)`: it holds something
/// else and was left as it is. (An edit an editor saves in the instant
/// between the read and the deletion is still deleted.)
fn remove_project_file(
    abs: &std::path::Path,
    path: &str,
    seen: Option<&String>,
) -> Result<Option<String>, String> {
    let _writes = crate::sources::lock_agent_writes();
    let now = match std::fs::read(abs) {
        Ok(bytes) => sha256_hex(&bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(format!(
                "{path} cannot be read ({e}), so it was not deleted"
            ));
        }
    };
    if seen != Some(&now) {
        return Ok(Some(now));
    }
    crate::sources::mark_self_write(abs);
    std::fs::remove_file(abs)
        .map(|()| None)
        .map_err(|e| format!("delete {}: {e}", abs.display()))
}

/// A file this apply was to delete changed after the plan was made (`seen`
/// is what it holds now) and stays. Journaled with those bytes: a retry of
/// this plan accepts them and keeps the file again; a further change makes
/// the plan stale.
fn keep_edited(
    progress: &mut ApplyProgress,
    report: &mut ApplyReport,
    path: &str,
    seen: String,
    manager: &str,
) {
    progress.written.insert(path.to_string(), seen);
    report.files_kept.push(path.to_string());
    report.warnings.push(Issue {
        code: "edited_file_kept".into(),
        path: Some(path.to_string()),
        message: format!(
            "{path} changed after the plan was made, so it was kept; {manager} no longer \
             manages it."
        ),
    });
}

/// Write a coding agent's file for an apply nobody reviewed: what is not as
/// the plan saw it is left as it is, not replaced with a copy saved first
/// ([`write_claude_file`]).
fn write_unreviewed(
    root: &std::path::Path,
    abs: &std::path::Path,
    file: &PlanFile,
    journaled: Option<&str>,
    text: &str,
) -> Result<ClaudeWrite, String> {
    let now = claude::read_sha(root, abs)?;
    unchanged(file, now.as_deref(), journaled, text)?;
    if now.as_deref() == Some(&sha256_hex(text.as_bytes())) {
        return Ok(ClaudeWrite::Resumed);
    }
    if claude::replace_file(root, abs, text.as_bytes(), now.as_deref())? {
        return Ok(ClaudeWrite::Replaced(None));
    }
    Err(left_alone(file))
}

/// Times [`write_claude_file`] judges a file again when it keeps changing
/// between the backup decision and the replace.
const CLAUDE_WRITE_ATTEMPTS: usize = 3;

/// What [`write_claude_file`] did.
#[derive(Debug, PartialEq, Eq)]
enum ClaudeWrite {
    /// The kit's bytes were already there (an earlier attempt of this plan
    /// wrote them): nothing was replaced now.
    Resumed,
    /// This attempt replaced the file; the copy of what it replaced, when
    /// one was needed.
    Replaced(Option<String>),
}

/// Write kit content over a coding agent's file, backing up first what it
/// replaces ([`back_up_replaced`]). The file is read again right before the
/// rename and replaced only if it still holds the bytes that decision was
/// made on: an edit seen in between is judged (and backed up) again. An
/// edit saved in the instant after that last read is still replaced (see
/// [`claude::replace_file`]).
fn write_claude_file(
    root: &std::path::Path,
    abs: &std::path::Path,
    file: &PlanFile,
    kit: &str,
    text: &str,
    backup_root: &std::path::Path,
) -> Result<ClaudeWrite, String> {
    for _ in 0..CLAUDE_WRITE_ATTEMPTS {
        let (backup, judged) = back_up_replaced(root, abs, file, kit, text, backup_root)?;
        if claude::replace_file(root, abs, text.as_bytes(), judged.as_deref())? {
            let already = judged.as_deref() == Some(sha256_hex(text.as_bytes()).as_str());
            return Ok(if already {
                ClaudeWrite::Resumed
            } else {
                ClaudeWrite::Replaced(backup)
            });
        }
    }
    Err(format!(
        "{} kept changing while it was being replaced; it was left as it is",
        file.path
    ))
}

/// Before writing kit content over a coding agent's file that holds something
/// else (someone else's skill, local edits, a file nobody records), copy it
/// out of the skills folder. Pristine content — the kit's previous
/// version, or another project's unedited copy of this kit, as the plan saw
/// it — is not copied. Returns the copy and the sha256 the decision was
/// made on (`None`: no file).
fn back_up_replaced(
    root: &std::path::Path,
    abs: &std::path::Path,
    file: &PlanFile,
    kit: &str,
    text: &str,
    backup_root: &std::path::Path,
) -> Result<(Option<String>, Option<String>), String> {
    let Some(current) = claude::read_text(root, abs)? else {
        return Ok((None, None));
    };
    let sha = sha256_hex(&current);
    if sha == sha256_hex(text.as_bytes()) {
        // Already the kit's bytes (an earlier attempt of this plan).
        return Ok((None, Some(sha)));
    }
    // Another project's unedited copy, only as long as these are the bytes
    // the plan judged (an edit since is backed up).
    let pristine_other = file.collision.as_ref().is_some_and(|c| {
        c.owner == SourceKind::Kit
            && c.kit.as_deref() == Some(kit)
            && c.modified == Some(false)
            && c.sha256.as_deref() == Some(sha.as_str())
    });
    if file.base.as_deref() == Some(sha.as_str()) || pristine_other {
        return Ok((None, Some(sha)));
    }
    let copy = claude::back_up(backup_root, &file.path, &current)?;
    Ok((Some(copy.display().to_string()), Some(sha)))
}

/// Per coding agent's skill folder, every file the apply deletes, each with
/// the other owners the review told were using it (`FolderView::shared_by`;
/// none for a row that did not say so, such as an edited one): an owner the
/// plan knew about that records one of them by now, or may be writing it,
/// keeps the folder's files unless the review named it for that file. A
/// file the review told was shared and the user chose to remove anyway was
/// removed knowing that, for those owners only. Whether its `default` was
/// `keep` says nothing about sharing.
fn claude_deletes_known_use(
    plan: &Plan,
    actions: &BTreeMap<String, FileAction>,
    seen: &BTreeMap<String, claude::FolderView>,
) -> BTreeMap<SkillFolder, claude::KnownUse> {
    let mut out: BTreeMap<SkillFolder, claude::KnownUse> = BTreeMap::new();
    for file in &plan.files {
        let (Some(skill), Some(action)) = (SkillFolder::of(&file.path), actions.get(&file.path))
        else {
            continue;
        };
        if !action.delete {
            continue;
        }
        let users = seen
            .get(&skill.prefix())
            .and_then(|v| v.shared_by.get(&file.path))
            .cloned()
            .unwrap_or_default();
        out.entry(skill)
            .or_default()
            .insert(file.path.clone(), users);
    }
    out
}

/// Run a marker operation, trying again (asynchronously, never blocking a
/// runtime thread) while another apply holds the folder's marker lock, for
/// up to [`claude::MARKER_LOCK_WAIT`].
async fn with_marker_retry<T>(
    mut op: impl FnMut() -> Result<T, claude::MarkerFail>,
) -> Result<T, claude::MarkerFail> {
    let deadline = std::time::Instant::now() + claude::MARKER_LOCK_WAIT;
    loop {
        match op() {
            Err(claude::MarkerFail::Busy(_)) if std::time::Instant::now() < deadline => {
                tokio::time::sleep(claude::MARKER_RETRY).await;
            }
            other => return other,
        }
    }
}

/// What [`claim_claude_folders`] registered.
#[derive(Debug, Default)]
struct ClaudeClaims {
    registered: BTreeSet<SkillFolder>,
    registrations: Vec<claude::Registration>,
}

/// Before any file is written, for the coding agents' skill folders:
///
/// - every folder the apply deletes from is checked again under its marker
///   lock: a project the plan did not know about using it now makes the
///   apply re-plan;
/// - this project is registered as a (pending) owner of every folder it
///   writes into. A folder whose files collide with someone else's (no
///   marker, another kit's) is taken over only when the review chose
///   overwrite; a marker that changed since the plan re-plans.
///
/// A marker lock another apply keeps holding, or a disk error, fails the
/// apply (`D517`). Whatever fails, the registrations already made are put
/// back, so nothing is left claimed by an apply that wrote nothing.
async fn claim_claude_folders(
    env: &KitsEnv,
    plan: &Plan,
    seen: &BTreeMap<String, claude::FolderView>,
    actions: &BTreeMap<String, FileAction>,
) -> Result<ClaudeClaims, ApplyError> {
    let mut claims = ClaudeClaims::default();
    let targets = plan.targets();
    // Per folder written into: the owner a reviewed overwrite takes it from
    // (`Some(None)`: files without a marker), or `None`.
    let mut writes: BTreeMap<SkillFolder, Option<Option<String>>> = BTreeMap::new();
    let mut deletes: BTreeSet<SkillFolder> = BTreeSet::new();
    let known_use = claude_deletes_known_use(plan, actions, seen);
    let no_use = claude::KnownUse::new();
    for file in &plan.files {
        let (Some(skill), Some(action)) = (SkillFolder::of(&file.path), actions.get(&file.path))
        else {
            continue;
        };
        if action.delete {
            deletes.insert(skill.clone());
        }
        if action.write.is_none() {
            continue;
        }
        let from = file.collision.as_ref().and_then(|c| match c.owner {
            SourceKind::Local => Some(None),
            SourceKind::Kit if c.kit.as_deref() != Some(plan.kit.as_str()) => Some(c.kit.clone()),
            _ => None,
        });
        let take = writes.entry(skill).or_default();
        if take.is_none() && action.decision == Decision::Overwrite {
            *take = from;
        }
    }
    // The folder's root; a plan never touches a target that was off when it
    // was made, and `revalidate` saw that it still is where it was.
    let root_of = |skill: &SkillFolder| {
        env.target_root(skill.target).ok_or_else(|| {
            ApplyError::Stale(format!(
                "the skills folder of {} was turned off after the plan was made",
                skill.target.readers()
            ))
        })
    };
    // Held by another apply: try again in a moment; a disk error: once the
    // problem it names is fixed.
    let d517 = |skill: &SkillFolder, what: &str, e: &claude::MarkerFail| {
        let when = match e {
            claude::MarkerFail::Busy(_) => "again in a moment",
            _ => "again once that is fixed",
        };
        ApplyError::Failed(format!(
            "D517 claude_marker: could not {what} the skill {}: {}. Nothing was written. Next: \
             call directory::kits::apply plan_id={} {when}.",
            targets.display_folder(skill),
            e.message(),
            plan.plan_id
        ))
    };
    for skill in &deletes {
        let root = root_of(skill)?;
        let checked = with_marker_retry(|| {
            claude::check_removal(
                root,
                skill,
                &plan.kit,
                &env.lock_path,
                seen.get(&skill.prefix()),
                known_use.get(skill).unwrap_or(&no_use),
            )
        })
        .await;
        match checked {
            Ok(None) => {}
            Ok(Some(why)) => {
                return Err(ApplyError::Stale(format!(
                    "{} is used again: {why} (it changed after the plan was made)",
                    targets.display_folder(skill)
                )));
            }
            Err(claude::MarkerFail::Changed(m)) => {
                return Err(ApplyError::Stale(format!(
                    "{m} (it changed after the plan was made)"
                )));
            }
            Err(e @ (claude::MarkerFail::Busy(_) | claude::MarkerFail::Io(_))) => {
                return Err(d517(skill, "check who else uses", &e));
            }
        }
    }
    for (skill, take) in &writes {
        let root = root_of(skill)?;
        let takeover = match take {
            Some(from) => claude::Takeover::Reviewed(from.as_deref()),
            None => claude::Takeover::No,
        };
        let registered = with_marker_retry(|| {
            claude::register_taking(root, skill, &plan.kit, &env.lock_path, takeover)
        })
        .await;
        match registered {
            Ok(reg) => {
                claims.registered.insert(skill.clone());
                claims.registrations.push(reg);
            }
            Err(e) => {
                undo_claims(env, plan, &claims).await;
                return Err(match e {
                    claude::MarkerFail::Changed(m) => {
                        ApplyError::Stale(format!("{m} (it changed after the plan was made)"))
                    }
                    e @ (claude::MarkerFail::Busy(_) | claude::MarkerFail::Io(_)) => {
                        d517(skill, "record this project as an owner of", &e)
                    }
                });
            }
        }
    }
    Ok(claims)
}

/// Put back the registrations of an apply that stops before writing any
/// file. Best effort: a registration that cannot be put back stays pending,
/// and only ever keeps files until its grace period ends.
async fn undo_claims(env: &KitsEnv, plan: &Plan, claims: &ClaudeClaims) {
    for reg in claims.registrations.iter().rev() {
        let Some(root) = env.target_root(reg.skill.target) else {
            continue;
        };
        let undone =
            with_marker_retry(|| claude::undo_registration(root, &plan.kit, &env.lock_path, reg))
                .await;
        if let Err(e) = undone {
            tracing::warn!(skill = %reg.skill.prefix(), error = %e.message(), "skill folder registration not undone");
        }
    }
}

/// After `kits.lock`: confirm this project as an owner of every coding agent's
/// skill folder its lock entry still holds a file of, and release the
/// folders it let go of (pruning those left empty). Problems come back as
/// report warnings: the files and the lock are already written, and a
/// marker that still names this project only ever keeps files.
async fn update_claude_markers(
    env: &KitsEnv,
    plan: &Plan,
    previous: Option<&LockedKit>,
    current: Option<&LockedKit>,
    registered: &BTreeSet<SkillFolder>,
) -> Vec<Issue> {
    let targets = plan.targets();
    let mut skills: BTreeSet<SkillFolder> = BTreeSet::new();
    for entry in [previous, current].into_iter().flatten() {
        skills.extend(entry.files.keys().filter_map(|p| SkillFolder::of(p)));
    }
    skills.extend(plan.files.iter().filter_map(|f| SkillFolder::of(&f.path)));
    let mut warnings = Vec::new();
    for skill in skills {
        // A target that is off keeps its markers as they are.
        let (true, Some(root)) = (
            targets.get(skill.target).enabled,
            env.target_root(skill.target),
        ) else {
            continue;
        };
        let prefix = skill.prefix();
        let owns = current.is_some_and(|c| {
            c.files
                .iter()
                .any(|(p, f)| p.starts_with(&prefix) && !f.skipped)
        });
        let was_registered = registered.contains(&skill);
        let op = if owns {
            claude::OwnerOp::Confirm {
                registered: was_registered,
            }
        } else {
            claude::OwnerOp::Release
        };
        let updated = with_marker_retry(|| {
            claude::update_owners(root, &skill, &plan.kit, &env.lock_path, op)
        })
        .await;
        if let Err(e) = updated {
            tracing::warn!(skill = %prefix, error = %e.message(), "skill folder ownership marker not updated");
            warnings.push(Issue {
                code: "claude_marker_not_updated".into(),
                path: Some(prefix.clone()),
                message: format!(
                    "The ownership marker of {} was not updated: {}. {}",
                    targets.display_folder(&skill),
                    e.message(),
                    if owns && was_registered {
                        "This project is still listed as an owner, so its files are kept."
                    } else if owns {
                        "Another project's removal may treat these files as unused until this kit is applied again."
                    } else {
                        "It may still name this project, which only ever keeps files."
                    }
                ),
            });
        }
        if !owns {
            claude::prune_empty(&root.join(&skill.name), root);
        }
    }
    warnings
}

/// After deleting a kit skill, drop directories it leaves empty, never
/// climbing above `skills_folder`.
fn prune_empty_dirs(file: &std::path::Path, skills_folder: &std::path::Path) {
    let mut dir = file.parent();
    while let Some(d) = dir {
        if !d.starts_with(skills_folder) || d == skills_folder {
            break;
        }
        if std::fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
}

/// Lock helper for `directory::kits::ignore`.
pub fn set_ignored(
    lock: &mut KitsLock,
    kit: &str,
    version: &str,
    ignore: bool,
) -> Result<(), String> {
    let entry = lock
        .kits
        .get_mut(kit)
        .ok_or_else(|| format!("D510 not_found: kit {kit:?} is not installed in this project."))?;
    entry.ignored_versions.retain(|v| v != version);
    if ignore {
        entry.ignored_versions.push(version.to_string());
        entry.ignored_versions.sort();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::lock::sha256_hex;
    use super::*;

    const KIT: &str = "acme/team";
    const PATH: &str = "claude-skills/iii-storage/SKILL.md";

    /// A Claude Code file another project installed through this kit and
    /// left unedited, holding `seen` when the plan was made.
    fn pristine_shared_file(seen: &str) -> PlanFile {
        serde_json::from_value(serde_json::json!({
            "path": PATH,
            "source": "skills/claude-code/iii-storage/SKILL.md",
            "kind": "skill",
            "target": "claude_code",
            "claude_skill": "iii-storage",
            "id": "iii-storage",
            "change": "added",
            "local": "occupied",
            "collision": {
                "owner": "kit",
                "kit": KIT,
                "modified": false,
                "sha256": sha256_hex(seen.as_bytes()),
            },
            "default": "overwrite",
            "options": ["overwrite", "keep"],
        }))
        .unwrap()
    }

    fn read(path: impl AsRef<std::path::Path>) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    /// The copy a [`ClaudeWrite::Replaced`] carries.
    fn copy_of(done: Result<ClaudeWrite, String>) -> String {
        match done {
            Ok(ClaudeWrite::Replaced(Some(copy))) => copy,
            other => panic!("expected a replacement with a copy, got {other:?}"),
        }
    }

    /// A file that already holds the kit's bytes is not written again: an
    /// edit saved right then would be lost to a rename.
    #[cfg(unix)]
    #[test]
    fn a_file_already_there_is_not_written_again() {
        use std::os::unix::fs::MetadataExt;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let abs = root.join("iii-storage/SKILL.md");
        std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
        std::fs::write(&abs, "kit\n").unwrap();
        let inode = || std::fs::metadata(&abs).unwrap().ino();
        let before = inode();
        // The plan saw nothing there; the file appeared since.
        let mut file = pristine_shared_file("theirs\n");
        (file.ours, file.collision) = (None, None);
        write_project_file(&abs, &file, None, "kit\n").unwrap();
        assert_eq!(
            write_unreviewed(&root, &abs, &file, None, "kit\n"),
            Ok(ClaudeWrite::Resumed)
        );
        assert_eq!(inode(), before);
        // With other bytes in it, it is left alone.
        std::fs::write(&abs, "mine\n").unwrap();
        assert!(write_project_file(&abs, &file, None, "kit\n").is_err());
        assert!(write_unreviewed(&root, &abs, &file, None, "kit\n").is_err());
        assert_eq!(read(&abs), "mine\n");
    }

    /// Another project's unedited copy is replaced without a backup only
    /// while it still holds the bytes the plan judged; a copy edited since
    /// is saved first, an earlier copy is never overwritten, and a retry
    /// that finds the kit's bytes already written says it resumed (the
    /// apply then reports the journaled copy) instead of replacing again.
    #[test]
    fn a_shared_copy_edited_after_the_plan_is_backed_up_before_it_is_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let backup_root = tmp.path().join("claude-replaced/kp_test");
        let abs = root.join("iii-storage/SKILL.md");
        std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
        let file = pristine_shared_file("theirs\n");
        let write = || write_claude_file(&root, &abs, &file, KIT, "kit\n", &backup_root);

        // As the plan saw it: pristine, no copy.
        std::fs::write(&abs, "theirs\n").unwrap();
        assert_eq!(write(), Ok(ClaudeWrite::Replaced(None)));
        assert!(!backup_root.exists());
        assert_eq!(read(&abs), "kit\n");

        // Edited after the plan was made: copied out first.
        std::fs::write(&abs, "edit A\n").unwrap();
        let first = copy_of(write());
        assert_eq!(read(&first), "edit A\n");
        assert_eq!(read(&abs), "kit\n");

        // Another edit for the same plan gets its own copy.
        std::fs::write(&abs, "edit B\n").unwrap();
        let second = copy_of(write());
        assert_ne!(second, first);
        assert_eq!(read(&second), "edit B\n");
        assert_eq!(read(&first), "edit A\n");
        assert_eq!(read(&abs), "kit\n");

        // A retry that finds the kit's bytes replaces nothing.
        assert_eq!(write(), Ok(ClaudeWrite::Resumed));
        assert_eq!(read(&abs), "kit\n");
    }
}
