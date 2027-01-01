//! The kit operations behind the `directory::kits::*` functions, written
//! against the [`KitRegistry`] and [`ComposeControl`] seams so every flow
//! runs in tests without an engine or a registry.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::apply::{ApplyError, ApplyReport, ApplyTiming, DecisionInput, apply_plan, options_text};
use super::claude::{self, SkillFolder, TargetFolder, Targets};
use super::compose::ComposeControl;
use super::kitref::{KitRef, VersionRef};
use super::lock::{FileState, KitsLock, LockedKit, file_state, local_sha};
use super::plan::{
    Decision, FileTarget, KitsEnv, LocalView, Plan, PlanContents, PlanKind, auto_applicable,
    build_install_plan, build_remove_plan, build_update_plan, summary, target_counts,
};
use super::registry::{Deprecation, KitDetail, KitRegistry, KitVersions, UpdateQuery, runs_on};
use super::store::{self, ApplyProgress, PlanRecord};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    /// A plan is waiting for review (or for `directory::kits::apply`).
    Planned,
    /// `apply=true` and the plan needed no review: it was applied.
    Applied,
    /// The installed version is already the one asked for.
    UpToDate,
    /// The project changed since the plan was made; this is a fresh plan.
    Replanned,
}

/// Response of `directory::download-kit`, `plan-update`, `remove` and `apply`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct KitPlanResponse {
    pub status: PlanStatus,
    pub kit: String,
    /// One sentence for a terminal user.
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Plan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<ApplyReport>,
}

/// Resolve a kit ref to the detail of one version.
pub async fn resolve_version(
    registry: &dyn KitRegistry,
    kit: &str,
    version: &VersionRef,
) -> Result<KitDetail, String> {
    let wanted = match version {
        VersionRef::Exact(v) | VersionRef::Tag(v) => v.clone(),
        VersionRef::Range(range) => {
            let versions = registry
                .versions(kit)
                .await?
                .ok_or_else(|| kit_not_found(kit))?;
            let req = semver::VersionReq::parse(range).map_err(|e| e.to_string())?;
            let newest = |versions: &KitVersions| {
                versions
                    .versions
                    .iter()
                    .filter_map(|v| semver::Version::parse(&v.version).ok())
                    .filter(|v| req.matches(v))
                    .max()
            };
            let found = match newest(&versions) {
                Some(v) => Some(v),
                // `versions` hides what this engine cannot run; asking for such a
                // match below makes the registry answer D521 instead of D510.
                None => registry.all_versions(kit).await?.as_ref().and_then(newest),
            };
            found.map(|v| v.to_string()).ok_or_else(|| {
                format!(
                    "D510 not_found: no version of {kit} satisfies {range:?}. \
                         Next: open the kit's versions in the registry."
                )
            })?
        }
    };
    match registry.detail(kit, &wanted).await? {
        Some(mut detail) => {
            if detail.id.is_empty() {
                detail.id = kit.to_string();
            }
            mark_workers_without_a_build(registry, &mut detail).await;
            Ok(detail)
        }
        None => match registry.detail(kit, "latest").await? {
            Some(_) => Err(format!(
                "D510 not_found: {kit} has no version or tag {wanted:?}. \
                 Next: call directory::download-kit kit={kit} for the latest release."
            )),
            None => Err(kit_not_found(kit)),
        },
    }
}

/// A worker with no build for this computer would fail `compose::add`, and with it the whole kit. What the registry
/// doesn't answer is left for Compose to say.
async fn mark_workers_without_a_build(registry: &dyn KitRegistry, detail: &mut KitDetail) {
    let host = env!("TARGET");
    let asked = detail.workers.iter_mut().map(|w| async move {
        let (Some("binary"), Some(version)) = (w.kind.as_deref(), w.resolved.as_deref()) else {
            return;
        };
        let targets = registry
            .worker_targets(&w.name, version)
            .await
            .unwrap_or_default();
        if !targets.is_empty() && !runs_on(host, &targets) {
            w.no_build_for = Some(host.to_string());
        }
    });
    futures_util::future::join_all(asked).await;
}

/// What the lock records as `requested`. An exact version installs exactly
/// that version but is recorded as its caret range (`1.3.0` → `^1.3.0`),
/// the way npm saves an exact install, so later compatible releases are
/// offered as updates. Tags and ranges are recorded as given.
pub fn requested_for(version: &VersionRef) -> String {
    match version {
        VersionRef::Exact(v) => format!("^{v}"),
        other => other.as_str().to_string(),
    }
}

fn kit_not_found(kit: &str) -> String {
    format!(
        "D510 not_found: kit {kit:?} does not exist in the registry. \
         Next: check the <author>/<kit> spelling on the registry's kits page."
    )
}

async fn compose_ok(compose: &dyn ComposeControl) -> bool {
    compose.available().await.is_ok()
}

fn save_plan(env: &KitsEnv, plan: &Plan, contents: PlanContents) -> Result<(), String> {
    store::save(
        &env.plans_dir,
        &PlanRecord {
            plan: plan.clone(),
            contents,
            progress: None,
            auto: false,
        },
    )
}

/// Drop older pending plans of the same kit and kind: one review at a time.
fn supersede(env: &KitsEnv, kit: &str, kind: PlanKind, keep: &str) {
    for record in store::for_kit(&env.plans_dir, kit, chrono::Utc::now()) {
        if record.plan.kind == kind && record.plan.plan_id != keep {
            let _ = store::delete(&env.plans_dir, &record.plan.plan_id);
        }
    }
}

/// A same-version update: it adds or restores the kit's skills for coding
/// agents.
fn is_repair(plan: &Plan) -> bool {
    plan.kind == PlanKind::Update && plan.from.is_some() && plan.from == plan.to
}

/// The agents a repair is for: "Claude Code", "other coding agents", or both.
fn repair_readers(plan: &Plan) -> String {
    let readers: Vec<&str> = FileTarget::ALL
        .into_iter()
        .filter(|t| plan.files.iter().any(|f| f.target == Some(*t)))
        .map(|t| t.readers())
        .collect();
    readers.join(" and ")
}

/// Does the installed kit need a same-version plan for its coding agents'
/// skills? Yes when the version ships some and, for a target that is on, the
/// lock records none of them (installed without the target) or one of them
/// is gone from disk.
fn needs_repair(env: &KitsEnv, locked: &LockedKit, detail: &KitDetail) -> bool {
    detail
        .skills
        .iter()
        .any(|s| s.path.starts_with(claude::SOURCE_PREFIX))
        && FileTarget::ALL
            .into_iter()
            .any(|target| target_needs_repair(env, locked, target))
}

fn target_needs_repair(env: &KitsEnv, locked: &LockedKit, target: FileTarget) -> bool {
    let Some(root) = env.target_root(target) else {
        return false;
    };
    let mut recorded = locked
        .files
        .iter()
        .filter(|(p, _)| SkillFolder::of(p).is_some_and(|skill| skill.target == target))
        .peekable();
    if recorded.peek().is_none() {
        return true;
    }
    recorded.any(|(path, f)| {
        !f.skipped
            && env
                .abs(path)
                .is_some_and(|abs| matches!(claude::read_sha(root, &abs), Ok(None)))
    })
}

/// The installed version is the one asked for: a repair plan when the
/// coding agents' skills need one (`None` when there is nothing to do).
async fn same_version_plan(
    env: &KitsEnv,
    registry: &dyn KitRegistry,
    view: &LocalView<'_>,
    locked: &LockedKit,
    detail: &KitDetail,
    requested: &str,
) -> Result<Option<(Plan, PlanContents)>, String> {
    if !needs_repair(env, locked, detail) {
        return Ok(None);
    }
    let (plan, contents) = build_update_plan(
        view,
        registry,
        locked,
        detail,
        requested,
        chrono::Utc::now(),
    )
    .await?;
    Ok((!plan.files.is_empty()).then_some((plan, contents)))
}

fn up_to_date(kit: &str, version: &str) -> KitPlanResponse {
    KitPlanResponse {
        status: PlanStatus::UpToDate,
        kit: kit.to_string(),
        message: format!("{kit} {version} is already installed."),
        plan: None,
        report: None,
    }
}

fn planned_message(plan: &Plan) -> String {
    let verb = match plan.kind {
        PlanKind::Install => format!("Install {} {}", plan.kit, plan.to.as_deref().unwrap_or("")),
        PlanKind::Update if is_repair(plan) => format!(
            "Repair {} {}: add its skills for {}",
            plan.kit,
            plan.to.as_deref().unwrap_or("?"),
            repair_readers(plan)
        ),
        PlanKind::Update => format!(
            "Update {} {} → {}",
            plan.kit,
            plan.from.as_deref().unwrap_or("?"),
            plan.to.as_deref().unwrap_or("?")
        ),
        PlanKind::Remove => format!("Remove {} {}", plan.kit, plan.from.as_deref().unwrap_or("")),
    };
    let mut extra = Vec::new();
    if !plan.blocking.is_empty() {
        extra.push(format!("blocked: {}", plan.blocking[0].message));
    }
    if !plan.warnings.is_empty() {
        extra.push(format!(
            "{} warning{}",
            plan.warnings.len(),
            if plan.warnings.len() == 1 { "" } else { "s" }
        ));
    }
    let undecided = undecided(plan);
    if !undecided.is_empty() {
        extra.push(format!(
            "{} decision(s) required: {}",
            undecided.len(),
            undecided.join(", ")
        ));
    }
    let extra = if extra.is_empty() {
        String::new()
    } else {
        format!(" ({})", extra.join("; "))
    };
    format!(
        "{verb} is planned{extra}. Review it in the ADE: Agents & Skills → Kits, or apply it with \
         `iii call directory::kits::apply plan_id={}`{}.",
        plan.plan_id,
        if undecided.is_empty() {
            ""
        } else {
            " and a choice in `decisions` for each of those paths"
        }
    )
}

/// The paths a plan has no default for, with their choices; a coding agent's
/// skill folder is one, by its folder key.
fn undecided(plan: &Plan) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for file in plan.files.iter().filter(|f| f.default.is_none()) {
        let key = SkillFolder::of(&file.path)
            .filter(|_| file.options.contains(&Decision::Overwrite))
            .map_or_else(|| file.path.clone(), |folder| folder.prefix());
        let line = format!("{key} ({})", options_text(file));
        if !out.contains(&line) {
            out.push(line);
        }
    }
    out
}

/// `directory::download-kit`.
#[allow(clippy::too_many_arguments)]
pub async fn download_kit(
    env: &KitsEnv,
    registry: &dyn KitRegistry,
    compose: &dyn ComposeControl,
    kit_ref: &str,
    apply: bool,
    timing: ApplyTiming,
    on_progress: &(dyn Fn(&ApplyProgress) + Send + Sync),
) -> Result<KitPlanResponse, String> {
    let parsed = KitRef::parse(kit_ref).map_err(|e| {
        format!("D511 invalid_input: {e}. Use kit=<author>/<kit>[@<version|tag|range>].")
    })?;
    let kit = parsed.id();
    let lock = env.read_lock()?;
    let installed = lock.kits.get(&kit).cloned();
    let (version, requested) = match (&parsed.version, &installed) {
        (Some(v), _) => (v.clone(), requested_for(v)),
        (None, Some(locked)) => (
            VersionRef::parse(&locked.requested).map_err(|e| format!("D511 invalid_input: {e}"))?,
            locked.requested.clone(),
        ),
        (None, None) => (VersionRef::Tag("latest".into()), "latest".to_string()),
    };
    let detail = resolve_version(registry, &kit, &version).await?;
    let available = compose_ok(compose).await;
    let view = LocalView::load(env, &lock, available);
    let now = chrono::Utc::now();
    let (plan, contents) = match &installed {
        Some(locked) if locked.version == detail.version => {
            match same_version_plan(env, registry, &view, locked, &detail, &requested).await? {
                Some(repair) => repair,
                None => return Ok(up_to_date(&kit, &locked.version)),
            }
        }
        Some(locked) => {
            build_update_plan(&view, registry, locked, &detail, &requested, now).await?
        }
        None => build_install_plan(&view, registry, &detail, &requested, now).await?,
    };
    save_plan(env, &plan, contents)?;
    supersede(env, &kit, plan.kind, &plan.plan_id);
    if apply && auto_applicable(&plan) {
        return run_apply(
            env,
            registry,
            compose,
            &plan.plan_id,
            &BTreeMap::new(),
            &[],
            timing,
            on_progress,
        )
        .await;
    }
    let mut message = planned_message(&plan);
    if apply {
        message = format!("Not applied automatically: the plan needs review. {message}");
    }
    Ok(KitPlanResponse {
        status: PlanStatus::Planned,
        kit,
        message,
        plan: Some(plan),
        report: None,
    })
}

/// `directory::kits::plan-update`.
pub async fn plan_update(
    env: &KitsEnv,
    registry: &dyn KitRegistry,
    compose: &dyn ComposeControl,
    kit: &str,
    version: Option<&str>,
) -> Result<KitPlanResponse, String> {
    super::kitref::validate_kit_id(kit).map_err(|e| format!("D511 invalid_input: {e}"))?;
    let lock = env.read_lock()?;
    let locked = lock
        .kits
        .get(kit)
        .cloned()
        .ok_or_else(|| not_installed(kit))?;
    let wanted = VersionRef::parse(version.unwrap_or(&locked.requested))
        .map_err(|e| format!("D511 invalid_input: {e}"))?;
    let requested = match version {
        Some(_) => requested_for(&wanted),
        None => locked.requested.clone(),
    };
    let detail = resolve_version(registry, kit, &wanted).await?;
    let available = compose_ok(compose).await;
    let view = LocalView::load(env, &lock, available);
    let (plan, contents) = if detail.version == locked.version {
        match same_version_plan(env, registry, &view, &locked, &detail, &requested).await? {
            Some(repair) => repair,
            None => {
                return Ok(KitPlanResponse {
                    status: PlanStatus::UpToDate,
                    kit: kit.to_string(),
                    message: format!("{kit} {} is up to date for {requested:?}.", locked.version),
                    plan: None,
                    report: None,
                });
            }
        }
    } else {
        build_update_plan(
            &view,
            registry,
            &locked,
            &detail,
            &requested,
            chrono::Utc::now(),
        )
        .await?
    };
    save_plan(env, &plan, contents)?;
    supersede(env, kit, plan.kind, &plan.plan_id);
    Ok(KitPlanResponse {
        status: PlanStatus::Planned,
        kit: kit.to_string(),
        message: planned_message(&plan),
        plan: Some(plan),
        report: None,
    })
}

fn not_installed(kit: &str) -> String {
    format!(
        "D510 not_found: kit {kit:?} is not installed in this project. \
         Next: call directory::kits::list to see installed kits."
    )
}

/// `directory::kits::remove`.
pub async fn plan_remove(
    env: &KitsEnv,
    compose: &dyn ComposeControl,
    kit: &str,
) -> Result<KitPlanResponse, String> {
    super::kitref::validate_kit_id(kit).map_err(|e| format!("D511 invalid_input: {e}"))?;
    let lock = env.read_lock()?;
    let locked = lock
        .kits
        .get(kit)
        .cloned()
        .ok_or_else(|| not_installed(kit))?;
    let available = compose_ok(compose).await;
    let view = LocalView::load(env, &lock, available);
    let (plan, contents) = build_remove_plan(&view, kit, &locked, chrono::Utc::now()).await?;
    save_plan(env, &plan, contents)?;
    supersede(env, kit, plan.kind, &plan.plan_id);
    Ok(KitPlanResponse {
        status: PlanStatus::Planned,
        kit: kit.to_string(),
        message: planned_message(&plan),
        plan: Some(plan),
        report: None,
    })
}

/// Rebuild a stale plan of the same kind (and target).
async fn replan(
    env: &KitsEnv,
    registry: &dyn KitRegistry,
    compose: &dyn ComposeControl,
    old: &Plan,
) -> Result<KitPlanResponse, String> {
    let _ = store::delete(&env.plans_dir, &old.plan_id);
    match old.kind {
        PlanKind::Remove => plan_remove(env, compose, &old.kit).await,
        PlanKind::Install | PlanKind::Update => {
            let target = old.to.clone().unwrap_or_else(|| old.requested.clone());
            let lock = env.read_lock()?;
            let detail = resolve_version(registry, &old.kit, &VersionRef::parse(&target)?).await?;
            let view = LocalView::load(env, &lock, compose_ok(compose).await);
            let now = chrono::Utc::now();
            let (plan, contents) = match lock.kits.get(&old.kit) {
                Some(locked) if locked.version == detail.version => {
                    match same_version_plan(env, registry, &view, locked, &detail, &old.requested)
                        .await?
                    {
                        Some(repair) => repair,
                        None => return Ok(up_to_date(&old.kit, &locked.version)),
                    }
                }
                Some(locked) => {
                    build_update_plan(&view, registry, locked, &detail, &old.requested, now).await?
                }
                None => build_install_plan(&view, registry, &detail, &old.requested, now).await?,
            };
            save_plan(env, &plan, contents)?;
            Ok(KitPlanResponse {
                status: PlanStatus::Planned,
                kit: old.kit.clone(),
                message: planned_message(&plan),
                plan: Some(plan),
                report: None,
            })
        }
    }
}

/// `directory::kits::apply`.
#[allow(clippy::too_many_arguments)]
pub async fn run_apply(
    env: &KitsEnv,
    registry: &dyn KitRegistry,
    compose: &dyn ComposeControl,
    plan_id: &str,
    decisions: &BTreeMap<String, DecisionInput>,
    remove_workers: &[String],
    timing: ApplyTiming,
    on_progress: &(dyn Fn(&ApplyProgress) + Send + Sync),
) -> Result<KitPlanResponse, String> {
    let record = store::load(&env.plans_dir, plan_id)?.ok_or_else(|| {
        format!(
            "D512 not_found: plan {plan_id:?} does not exist (applied, discarded or expired). \
             Next: call directory::kits::list to see pending plans."
        )
    })?;
    let old = record.plan.clone();
    match apply_plan(
        env,
        registry,
        compose,
        record,
        decisions,
        remove_workers,
        timing,
        on_progress,
    )
    .await
    {
        Ok(report) => {
            let message = applied_message(&old, &report);
            Ok(KitPlanResponse {
                status: PlanStatus::Applied,
                kit: old.kit.clone(),
                message,
                plan: None,
                report: Some(report),
            })
        }
        Err(ApplyError::Stale(reason)) => {
            let mut fresh = replan(env, registry, compose, &old).await?;
            if fresh.status == PlanStatus::Planned {
                fresh.status = PlanStatus::Replanned;
                fresh.message = format!("Not applied: {reason}. {}", fresh.message);
            }
            Ok(fresh)
        }
        Err(ApplyError::Failed(e)) => Err(e),
    }
}

pub(crate) fn applied_message(plan: &Plan, report: &ApplyReport) -> String {
    let what = match plan.kind {
        PlanKind::Update if is_repair(plan) => format!(
            "Repaired {} {} (skills for {})",
            plan.kit,
            plan.to.as_deref().unwrap_or("?"),
            repair_readers(plan)
        ),
        PlanKind::Install => format!(
            "Installed {} {}",
            plan.kit,
            plan.to.as_deref().unwrap_or("")
        ),
        PlanKind::Update => format!(
            "Updated {} {} → {}",
            plan.kit,
            plan.from.as_deref().unwrap_or("?"),
            plan.to.as_deref().unwrap_or("?")
        ),
        PlanKind::Remove => format!("Removed {}", plan.kit),
    };
    let mut parts = vec![format!(
        "{} file(s) written",
        report.files_written.len() + report.files_merged.len()
    )];
    if !report.files_removed.is_empty() {
        parts.push(format!("{} removed", report.files_removed.len()));
    }
    if !report.files_kept.is_empty() {
        parts.push(format!("{} kept", report.files_kept.len()));
    }
    let workers = report.workers_added.len() + report.workers_updated.len();
    if workers > 0 {
        parts.push(format!("{workers} worker(s) added or updated"));
    }
    let mut message = format!("{what}: {}.", parts.join(", "));
    for w in &report.warnings {
        message.push(' ');
        message.push_str(&w.message);
    }
    message
}

/// `directory::kits::discard`.
pub fn discard(env: &KitsEnv, plan_id: &str) -> Result<bool, String> {
    store::delete(&env.plans_dir, plan_id)
}

// ───────────────────────── update checks ─────────────────────────────

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KitUpdate {
    pub current: String,
    /// Newest version satisfying `requested`, unless the user ignored it.
    pub available: Option<String>,
    pub latest: Option<String>,
    pub major: bool,
    /// `available` would be this version, but the user ignored it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignored: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deprecation: Option<Deprecation>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_found: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UpdatesCache {
    pub checked_at: Option<String>,
    #[serde(default)]
    pub kits: BTreeMap<String, KitUpdate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn read_updates(env: &KitsEnv) -> UpdatesCache {
    std::fs::read(&env.updates_cache)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn write_updates(env: &KitsEnv, cache: &UpdatesCache) {
    if let Ok(bytes) = serde_json::to_vec_pretty(cache)
        && let Err(e) = crate::sources::write_file_atomic(&env.updates_cache, &bytes)
    {
        tracing::warn!(error = %e, "could not cache kit update check");
    }
}

/// `directory::kits::check-updates`: ask the registry about every installed
/// kit (or one), honour `ignored_versions`, cache the answer. Returns the
/// cache and whether the set of available updates changed.
pub async fn check_updates(
    env: &KitsEnv,
    registry: &dyn KitRegistry,
    only: Option<&str>,
) -> Result<(UpdatesCache, bool), String> {
    let lock = env.read_lock()?;
    let queries: Vec<UpdateQuery> = lock
        .kits
        .iter()
        .filter(|(k, _)| only.is_none_or(|o| o == k.as_str()))
        .map(|(k, l)| UpdateQuery {
            kit: k.clone(),
            version: l.version.clone(),
            requested: l.requested.clone(),
        })
        .collect();
    if let Some(o) = only
        && queries.is_empty()
    {
        return Err(not_installed(o));
    }
    let previous = read_updates(env);
    let mut cache = UpdatesCache {
        checked_at: Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
        kits: if only.is_some() {
            previous.kits.clone()
        } else {
            BTreeMap::new()
        },
        error: None,
    };
    let answers = match registry.updates(&queries).await {
        Ok(a) => a,
        Err(e) => {
            cache.kits = previous.kits.clone();
            cache.error = Some(e.clone());
            write_updates(env, &cache);
            return Err(e);
        }
    };
    for answer in answers {
        let Some(locked) = lock.kits.get(&answer.kit) else {
            continue;
        };
        let ignored = answer
            .available
            .as_ref()
            .filter(|v| locked.ignored_versions.contains(v))
            .cloned();
        cache.kits.insert(
            answer.kit.clone(),
            KitUpdate {
                current: locked.version.clone(),
                available: if ignored.is_some() {
                    None
                } else {
                    answer.available.clone()
                },
                latest: answer.latest.clone(),
                major: answer.major && ignored.is_none(),
                ignored,
                deprecation: answer.deprecation.clone(),
                not_found: answer.not_found,
            },
        );
    }
    // Forget kits that are no longer installed.
    cache.kits.retain(|k, _| lock.kits.contains_key(k));
    let changed = available_set(&cache) != available_set(&previous);
    write_updates(env, &cache);
    Ok((cache, changed))
}

fn available_set(cache: &UpdatesCache) -> BTreeMap<String, String> {
    cache
        .kits
        .iter()
        .filter_map(|(k, u)| u.available.clone().map(|v| (k.clone(), v)))
        .collect()
}

// ───────────────────────── list / get ────────────────────────────────

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FileCounts {
    pub agents: usize,
    /// iii skill files (the coding agents' copies are counted apart, in
    /// `claude_files` and `agents_skills_files`).
    pub skills: usize,
    /// Claude Code skill folders the lock records (kept ones included).
    #[serde(default)]
    pub claude_skills: usize,
    /// Claude Code skill files the lock records (kept ones included).
    #[serde(default)]
    pub claude_files: usize,
    /// Claude Code skill files the lock records as installed that are gone
    /// from disk (also counted in `missing`).
    #[serde(default)]
    pub claude_missing: usize,
    /// The same three for the folder the other coding agents read: skill
    /// folders, files, and files gone from disk.
    #[serde(default)]
    pub agents_skills: usize,
    #[serde(default)]
    pub agents_skills_files: usize,
    #[serde(default)]
    pub agents_skills_missing: usize,
    pub intact: usize,
    pub edited: usize,
    pub missing: usize,
    pub skipped: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InstalledKit {
    pub kit: String,
    pub version: String,
    pub requested: String,
    pub installed_at: String,
    pub workers: BTreeMap<String, String>,
    pub files: FileCounts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<KitUpdate>,
    pub registry_url: String,
    /// Plans of this kit waiting for review.
    pub pending: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KitsListing {
    pub kits: Vec<InstalledKit>,
    /// Pending plans (summaries).
    pub pending: Vec<serde_json::Value>,
    pub updates_checked_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updates_error: Option<String>,
    /// Pending plans plus available updates: what the Kits badge counts.
    pub attention: usize,
    pub lock_path: String,
    /// Where kits install Claude Code skills on this host. Its presence
    /// tells a client this iii-directory has the Claude Code target.
    pub claude_code: TargetFolder,
    /// Where kits install the copies the other coding agents on this host
    /// read (Codex, OpenCode, …): `~/.agents/skills`.
    #[serde(default)]
    pub agents_skills: TargetFolder,
}

/// A file's sha on disk. A coding agent's file is read without following
/// links below its skills folder; one that cannot be read is `Err`.
fn installed_sha(env: &KitsEnv, path: &str) -> Result<Option<String>, String> {
    let Some(abs) = env.abs(path) else {
        return Ok(None);
    };
    match FileTarget::of(path).and_then(|t| env.target_root(t)) {
        Some(root) => claude::read_sha(root, &abs),
        None => Ok(local_sha(&abs)),
    }
}

fn counts_for(env: &KitsEnv, kit: &str, locked: &LockedKit) -> (FileCounts, Vec<InstalledFile>) {
    let mut counts = FileCounts::default();
    let mut files = Vec::new();
    let mut owners: BTreeMap<SkillFolder, claude::FolderOwner> = BTreeMap::new();
    // Recorded with a target off as much as on. A path this worker does not
    // write (a hand-edited lock) is ignored.
    let recorded = || {
        locked
            .files
            .keys()
            .map(String::as_str)
            .filter(|p| SkillFolder::of(p).is_some())
    };
    (counts.claude_skills, counts.claude_files) = target_counts(FileTarget::ClaudeCode, recorded());
    (counts.agents_skills, counts.agents_skills_files) =
        target_counts(FileTarget::AgentsSkills, recorded());
    for (path, entry) in &locked.files {
        let skill = SkillFolder::of(path);
        // Target off: the folder is unknown, so the file's state is too. It
        // is never counted as missing, and is left out of the file list.
        if let Some(target) = FileTarget::of(path)
            && (skill.is_none() || env.target_root(target).is_none())
        {
            continue;
        }
        let (local, state) = match installed_sha(env, path) {
            Ok(local) => {
                let state = file_state(entry, local.as_deref());
                (local, state)
            }
            // A link or an unreadable file: not what the kit wrote, as far
            // as anyone can tell.
            Err(_) if entry.skipped => (None, FileState::Skipped),
            Err(_) => (None, FileState::Edited),
        };
        match skill.as_ref().map(|skill| skill.target) {
            Some(FileTarget::ClaudeCode) => {
                counts.claude_missing += (state == FileState::Missing) as usize;
            }
            Some(FileTarget::AgentsSkills) => {
                counts.agents_skills_missing += (state == FileState::Missing) as usize;
            }
            None if path.starts_with("agents/") => counts.agents += 1,
            None => counts.skills += 1,
        }
        match state {
            FileState::Intact => counts.intact += 1,
            FileState::Edited => counts.edited += 1,
            FileState::Missing => counts.missing += 1,
            FileState::Skipped => counts.skipped += 1,
        }
        let root = skill.as_ref().and_then(|s| env.target_root(s.target));
        let written_by = match (&skill, &local, root) {
            (Some(skill), Some(local), Some(root)) if state == FileState::Edited => {
                let owner = owners
                    .entry(skill.clone())
                    .or_insert_with(|| claude::folder_owner(root, skill, kit, &env.lock_path));
                match owner {
                    claude::FolderOwner::ThisKit { others } => others
                        .iter()
                        .find(|o| o.wrote(path, local))
                        .map(|o| WrittenBy {
                            project: o.project.display().to_string(),
                            version: o.version.clone(),
                        }),
                    _ => None,
                }
            }
            _ => None,
        };
        files.push(InstalledFile {
            path: path.clone(),
            kind: if path.starts_with("agents/") {
                "agent".into()
            } else {
                "skill".into()
            },
            id: super::paths::agent_id_for_path(path)
                .or_else(|| claude::id_for_path(path))
                .unwrap_or_else(|| {
                    path.trim_start_matches("skills/")
                        .trim_end_matches(".md")
                        .to_string()
                }),
            target: skill.as_ref().map(|skill| skill.target),
            claude_skill: skill
                .filter(|skill| skill.target == FileTarget::ClaudeCode)
                .map(|skill| skill.name),
            state,
            sha256: entry.sha256.clone(),
            local_sha256: local,
            written_by,
        });
    }
    (counts, files)
}

/// `directory::kits::list`.
pub fn list(env: &KitsEnv) -> Result<KitsListing, String> {
    let lock = env.read_lock()?;
    let now = chrono::Utc::now();
    let pending = store::list(&env.plans_dir, now);
    let updates = read_updates(env);
    let kits: Vec<InstalledKit> = lock
        .kits
        .iter()
        .map(|(kit, locked)| {
            let (files, _) = counts_for(env, kit, locked);
            InstalledKit {
                kit: kit.clone(),
                version: locked.version.clone(),
                requested: locked.requested.clone(),
                installed_at: locked.installed_at.clone(),
                workers: locked.workers.clone(),
                files,
                update: updates
                    .kits
                    .get(kit)
                    .filter(|u| u.current == locked.version)
                    .cloned(),
                registry_url: env.kit_web_url(kit),
                pending: pending
                    .iter()
                    .filter(|r| &r.plan.kit == kit)
                    .map(|r| r.plan.plan_id.clone())
                    .collect(),
            }
        })
        .collect();
    let targets = Targets::of(env);
    let attention = pending.len()
        + kits
            .iter()
            .filter(|k| {
                k.update.as_ref().is_some_and(|u| u.available.is_some())
                    && !pending
                        .iter()
                        .any(|r| r.plan.kit == k.kit && r.plan.kind == PlanKind::Update)
            })
            .count();
    Ok(KitsListing {
        kits,
        pending: pending.iter().map(|r| summary(&r.plan)).collect(),
        updates_checked_at: updates.checked_at,
        updates_error: updates.error,
        attention,
        lock_path: env.lock_path.display().to_string(),
        claude_code: targets.claude_code,
        agents_skills: targets.agents_skills,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InstalledFile {
    pub path: String,
    pub kind: String,
    /// Agent id, or the skill id (a coding agent's file: `<name>` for its
    /// `SKILL.md`, `<name>/<rest>` otherwise).
    pub id: String,
    /// `claude_code` for a Claude Code skill's file, `agents_skills` for the
    /// copy the other coding agents read; absent for the project's files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<FileTarget>,
    /// The Claude Code skill (folder name) the file belongs to; only with
    /// `target: claude_code`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_skill: Option<String>,
    pub state: FileState,
    /// Base sha256 from the lock.
    pub sha256: String,
    /// sha256 on disk, `null` when missing.
    pub local_sha256: Option<String>,
    /// An `edited` file of a coding agent whose content another project's install
    /// of the same kit wrote (that project updated the shared folder).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written_by: Option<WrittenBy>,
}

/// Another project that wrote a file of a shared skill folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WrittenBy {
    /// Its folder (absolute).
    pub project: String,
    /// Its installed version of the kit.
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KitInfo {
    #[serde(flatten)]
    pub installed: InstalledKit,
    pub file_list: Vec<InstalledFile>,
    /// Registry detail of the installed version, when reachable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<KitDetail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readme: Option<String>,
    /// Workers as Compose has them now.
    pub worker_status: Vec<serde_json::Value>,
    /// Where kits install Claude Code skills on this host.
    pub claude_code: TargetFolder,
    /// Where kits install the copies the other coding agents read.
    #[serde(default)]
    pub agents_skills: TargetFolder,
}

/// `directory::kits::get`.
pub async fn get(
    env: &KitsEnv,
    registry: &dyn KitRegistry,
    kit: &str,
    include_registry: bool,
) -> Result<KitInfo, String> {
    let listing = list(env)?;
    let installed = listing
        .kits
        .into_iter()
        .find(|k| k.kit == kit)
        .ok_or_else(|| not_installed(kit))?;
    let lock = env.read_lock()?;
    let locked = &lock.kits[kit];
    let (_, mut file_list) = counts_for(env, kit, locked);
    for f in &mut file_list {
        if f.kind == "skill"
            && f.target.is_none()
            && let Some(source) = super::paths::source_for_install_path(kit, &f.path)
            && let Some(id) = super::paths::skill_id_for_source(kit, &source)
        {
            f.id = id;
        }
    }
    let targets = Targets::of(env);
    let (detail, readme) = if include_registry {
        let detail = registry.detail(kit, &locked.version).await.ok().flatten();
        let readme = registry.readme(kit, &locked.version).await.ok().flatten();
        (detail, readme)
    } else {
        (None, None)
    };
    let declared = super::compose::declared_workers(&env.compose_file);
    let worker_status = locked
        .workers
        .iter()
        .map(|(name, range)| {
            let d = declared.get(name);
            let installed = d.and_then(|d| d.resolved.clone());
            serde_json::json!({
                "name": name,
                "range": range,
                "declared": d.and_then(|d| d.selector.clone()),
                "installed": installed,
                "satisfied": installed.as_deref().and_then(|v| super::kitref::satisfies(range, v)),
                "path": d.is_some_and(|d| d.path),
                "registry_url": env.worker_web_url(name),
            })
        })
        .collect();
    Ok(KitInfo {
        installed,
        file_list,
        detail,
        readme,
        worker_status,
        claude_code: targets.claude_code,
        agents_skills: targets.agents_skills,
    })
}

/// `directory::kits::diff`: the base the kit installed and the file on disk.
/// Response of `directory::kits::diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FileSides {
    pub kit: String,
    pub path: String,
    /// What the kit installed (the lock's base), from the registry; `null`
    /// when the registry does not have it.
    pub base: Option<String>,
    /// The file on disk, `null` when it is missing.
    pub local: Option<String>,
    pub state: FileState,
}

pub async fn file_sides(
    env: &KitsEnv,
    registry: &dyn KitRegistry,
    kit: &str,
    path: &str,
) -> Result<FileSides, String> {
    let lock = env.read_lock()?;
    let locked = lock.kits.get(kit).ok_or_else(|| not_installed(kit))?;
    let entry = locked
        .files
        .get(path)
        .ok_or_else(|| format!("D510 not_found: {path} is not a file of {kit}."))?;
    // A coding agent's file follows the planner's rules: a link, a folder in
    // its place or a file that cannot be read is not what the kit wrote
    // (`edited`, with no local side), never `missing`. The state comes from
    // the bytes on disk, as the planner hashes them; only the text shown is
    // decoded (lossily).
    let (bytes, unreadable) = match FileTarget::of(path) {
        None => (env.abs(path).and_then(|p| std::fs::read(p).ok()), false),
        Some(target) => {
            let Some(root) = env.target_root(target) else {
                return Err(format!(
                    "D510 not_found: {path} is a skill file for {}, and that target is off on \
                     this engine ({}), so it has no file here.",
                    target.readers(),
                    match target {
                        FileTarget::ClaudeCode => "claude_skills_folder",
                        FileTarget::AgentsSkills => "kit_agents_skills_folder",
                    }
                ));
            };
            let Some(abs) = env.abs(path) else {
                return Err(format!(
                    "D510 not_found: {path} is not a valid install path."
                ));
            };
            match claude::read_text(root, &abs) {
                Ok(bytes) => (bytes, false),
                Err(_) => (None, true),
            }
        }
    };
    let base = registry.blob(&entry.sha256).await?;
    let state = if unreadable {
        if entry.skipped {
            FileState::Skipped
        } else {
            FileState::Edited
        }
    } else {
        file_state(
            entry,
            bytes.as_deref().map(super::lock::sha256_hex).as_deref(),
        )
    };
    let local = bytes.map(|b| String::from_utf8_lossy(&b).into_owned());
    Ok(FileSides {
        kit: kit.to_string(),
        path: path.to_string(),
        base,
        local,
        state,
    })
}

/// Kit namespaces (`<handle>/<kit>`) from the project's lock, for the skill
/// reader. Never fails.
pub fn kit_namespaces() -> Vec<String> {
    KitsLock::read_lenient(&super::paths::kits_lock()).namespaces()
}
