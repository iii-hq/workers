//! What iii-directory installs without being asked.
//!
//! * [`BASE_KIT`]: every project that runs iii-directory starts from it (the
//!   `default` agent profile and the skills that go with it).
//! * The copies of an installed kit's skills for a coding agent that got to
//!   this machine after the kit did (Claude Code installed today, the kit
//!   last week).
//!
//! Both go through the same plans a review shows, applied with
//! [`cautious`] decisions: only what is free is written. A file that is
//! already there (the project's own profile, another kit's, someone's skill
//! folder) is kept, and `kits.lock` records it as kept, as a reviewer's
//! "keep" would; the log and the report warn of each ([`kept_warnings`]).
//! Nothing here ever updates a kit: a new version waits for a review, like
//! any other.
//!
//! Removing [`BASE_KIT`] is remembered in `kits.lock` (`removed`), so it does
//! not come back on the next start; installing it again forgets that.

use std::collections::{BTreeMap, BTreeSet};

use super::apply::{ApplyError, ApplyTiming, DecisionInput, apply_plan};
use super::claude::{SOURCE_PREFIX, SkillFolder};
use super::compose::ComposeControl;
use super::kitref::VersionRef;
use super::lock::{KitsLock, LockedKit};
use super::origin::SourceKind;
use super::plan::{
    Decision, FileTarget, Issue, KitsEnv, LocalView, Plan, PlanContents, WorkerAction,
    build_install_plan, build_update_plan,
};
use super::registry::KitRegistry;
use super::service::{KitPlanResponse, PlanStatus, applied_message, resolve_version};
use super::store::{self, PlanRecord};

/// The kit every project starts from. Its `agents/default.md` is also the
/// text of the built-in `default` profile ([`crate::bundled`]), which serves
/// until the kit is installed and after it is removed.
pub const BASE_KIT: &str = "iii/base";

/// Something to install by itself.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Job {
    /// [`BASE_KIT`] is not in this project.
    Base,
    /// An installed kit's skills have no copy for these coding agents yet.
    Copies {
        kit: String,
        version: String,
        targets: BTreeSet<FileTarget>,
    },
}

impl Job {
    pub fn kit(&self) -> &str {
        match self {
            Self::Base => BASE_KIT,
            Self::Copies { kit, .. } => kit,
        }
    }
}

/// What is missing from this project now. A kit with a plan waiting for
/// review is left to that review.
pub fn jobs(env: &KitsEnv, lock: &KitsLock) -> Vec<Job> {
    let waiting = |kit: &str| !store::for_kit(&env.plans_dir, kit, chrono::Utc::now()).is_empty();
    let base = !lock.kits.contains_key(BASE_KIT) && !lock.removed.iter().any(|k| k == BASE_KIT);
    base.then_some(Job::Base)
        .into_iter()
        .chain(lock.kits.iter().filter_map(|(kit, locked)| {
            let targets = missing_targets(env, kit, locked);
            (!targets.is_empty()).then(|| Job::Copies {
                kit: kit.clone(),
                version: locked.version.clone(),
                targets,
            })
        }))
        .filter(|job| !waiting(job.kit()))
        .collect()
}

/// The targets that are on and that `kits.lock` records no file of, for a
/// kit that ships skills for coding agents.
fn missing_targets(env: &KitsEnv, kit: &str, locked: &LockedKit) -> BTreeSet<FileTarget> {
    let iii_copies = format!(
        "skills/{kit}/{}",
        SOURCE_PREFIX.trim_start_matches("skills/")
    );
    if !locked.files.keys().any(|p| p.starts_with(&iii_copies)) {
        return BTreeSet::new();
    }
    FileTarget::ALL
        .into_iter()
        .filter(|t| env.target_root(*t).is_some())
        .filter(|t| !locked.files.keys().any(|p| FileTarget::of(p) == Some(*t)))
        .collect()
}

/// How a job ended.
#[derive(Debug)]
pub enum Outcome {
    Done(Box<KitPlanResponse>),
    /// There is nothing for it, now or later (no valid skill to copy, or a
    /// version its author withdrew).
    Nothing,
    /// Not to be done now: a review of the kit started, or the kit changed.
    Later,
}

/// Do one job, if it is still to be done.
pub async fn run(
    env: &KitsEnv,
    registry: &dyn KitRegistry,
    compose: &dyn ComposeControl,
    job: &Job,
    timing: ApplyTiming,
) -> Result<Outcome, String> {
    let lock = env.read_lock()?;
    if !jobs(env, &lock).contains(job) {
        return Ok(Outcome::Later);
    }
    let now = chrono::Utc::now();
    store::delete_auto(&env.plans_dir, job.kit(), now);
    let view = LocalView::load(env, &lock, compose.available().await.is_ok());
    let (plan, contents) = match job {
        Job::Base => {
            let latest = VersionRef::Tag("latest".into());
            let detail = resolve_version(registry, BASE_KIT, &latest).await?;
            build_install_plan(&view, registry, &detail, latest.as_str(), now).await?
        }
        Job::Copies { kit, targets, .. } => {
            let locked = &lock.kits[kit];
            let installed = VersionRef::Exact(locked.version.clone());
            let detail = resolve_version(registry, kit, &installed).await?;
            let (mut plan, contents) =
                build_update_plan(&view, registry, locked, &detail, &locked.requested, now).await?;
            // Only the copies that never were: a file someone deleted from
            // another agent's folder stays deleted. What the plan leaves
            // out, `kits.lock` keeps as it is.
            plan.files
                .retain(|f| f.target.is_some_and(|t| targets.contains(&t)));
            // Copying files is no reason to touch the compose file, and a
            // version its author withdrew is not spread any further.
            for worker in &mut plan.workers {
                worker.action = WorkerAction::None;
            }
            plan.blocking.clear();
            if plan.files.is_empty() || plan.deprecation.is_some() {
                return Ok(Outcome::Nothing);
            }
            (plan, contents)
        }
    };
    apply_now(env, registry, compose, plan, contents, timing)
        .await
        .map(|done| Outcome::Done(Box::new(done)))
}

/// Apply a plan nobody reviews. It is never left waiting: one that fails is
/// dropped, and the next try makes a new one from what is on disk then.
async fn apply_now(
    env: &KitsEnv,
    registry: &dyn KitRegistry,
    compose: &dyn ComposeControl,
    plan: Plan,
    contents: PlanContents,
    timing: ApplyTiming,
) -> Result<KitPlanResponse, String> {
    let decisions = cautious(&plan);
    let record = PlanRecord {
        plan: plan.clone(),
        contents,
        progress: None,
        auto: true,
    };
    let applied = apply_plan(
        env,
        registry,
        compose,
        record,
        &decisions,
        &[],
        timing,
        &|_| {},
    )
    .await;
    match applied {
        Ok(mut report) => {
            let kept = kept_warnings(&plan, &decisions);
            for warning in &kept {
                tracing::warn!(
                    kit = %plan.kit,
                    path = warning.path.as_deref().unwrap_or_default(),
                    "{}",
                    warning.message
                );
            }
            report.warnings.extend(kept);
            Ok(KitPlanResponse {
                status: PlanStatus::Applied,
                kit: plan.kit.clone(),
                message: applied_message(&plan, &report),
                plan: None,
                report: Some(report),
            })
        }
        Err(e) => {
            let _ = store::delete(&env.plans_dir, &plan.plan_id);
            Err(match e {
                ApplyError::Stale(why) => format!("the project changed meanwhile: {why}"),
                ApplyError::Failed(why) => why,
            })
        }
    }
}

/// One warning for each file the kit did not write because something that is
/// not its own is there: nobody saw the plan that says so. A skill folder
/// counts as one.
fn kept_warnings(plan: &Plan, decisions: &BTreeMap<String, DecisionInput>) -> Vec<Issue> {
    let mut seen = BTreeSet::new();
    plan.files
        .iter()
        .filter(|f| decisions.contains_key(&f.path))
        .filter_map(|f| {
            let path = SkillFolder::of(&f.path).map_or_else(|| f.path.clone(), |s| s.prefix());
            seen.insert(path.clone()).then(|| Issue {
                code: "existing_file_kept".into(),
                message: format!(
                    "{}'s {path} was not written: one is already here ({}), and it stays.",
                    plan.kit,
                    f.note.as_deref().unwrap_or("not this kit's")
                ),
                path: Some(path),
            })
        })
        .collect()
}

/// The decisions of someone careful who is not there to be asked: keep
/// whatever is not free. The plan's own default stands only where nothing is
/// in the way, or where what is there is this same kit's: another project on
/// the machine installed it (unedited), or the file is already identical to
/// the kit's. A skill folder is decided as a whole.
fn cautious(plan: &Plan) -> BTreeMap<String, DecisionInput> {
    let in_the_way = |f: &super::plan::PlanFile| {
        f.default.is_none()
            || f.collision.as_ref().is_some_and(|c| {
                c.owner != SourceKind::Kit || c.kit.as_deref() != Some(plan.kit.as_str())
            })
    };
    let taken: BTreeSet<SkillFolder> = plan
        .files
        .iter()
        .filter(|f| in_the_way(f))
        .filter_map(|f| SkillFolder::of(&f.path))
        .collect();
    plan.files
        .iter()
        .filter(|f| {
            in_the_way(f) || SkillFolder::of(&f.path).is_some_and(|skill| taken.contains(&skill))
        })
        .filter(|f| f.options.contains(&Decision::Keep))
        .map(|f| (f.path.clone(), DecisionInput::Choice(Decision::Keep)))
        .collect()
}
