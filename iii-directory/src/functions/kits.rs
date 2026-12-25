//! `directory::download-kit` and `directory::kits::*` — install, update and
//! remove kits through reviewed plans (see [`crate::kits`]).
//!
//! Every write goes plan → review → apply: `download-kit`, `plan-update`
//! and `remove` only build a plan (stored for 24h under
//! `.iii/directory/kit-plans/`), and `apply` executes one. The plan JSON is
//! the contract the Kits page and the chat cards render.

use crate::fx::ProjectFolder;
use iii_sdk::fx::{Fx, Write};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::{SharedConfig, SkillsConfig};
use crate::events;
use crate::functions::skills::{Asked, RegisteredWorkersCache};
use crate::kits::apply::{ApplyTiming, DecisionInput};
use crate::kits::auto;
use crate::kits::compose::EngineCompose;
use crate::kits::plan::{KitsEnv, Plan, PlanContents, PlanKind};
use crate::kits::registry::HttpKitRegistry;
use crate::kits::service::{self, KitPlanResponse, PlanStatus};
use crate::kits::store::{self, ApplyProgress};

/// How soon after boot what installs by itself is looked at, how often after
/// that a coding agent new to this machine is noticed, and how long a failed
/// try (the registry is out of reach) waits at most for the next.
const AUTO_INSTALL_AFTER: Duration = Duration::from_secs(3);
const AUTO_INSTALL_EVERY: Duration = Duration::from_secs(60);
const AUTO_INSTALL_MAX_WAIT: Duration = Duration::from_secs(60 * 60);

/// How often installed kits are checked for updates (also at boot).
const UPDATE_CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DownloadKitInput {
    /// `<author>/<kit>`, optionally `@<version|tag|range>` (default: the
    /// installed kit's `requested`, else `latest`).
    pub kit: String,
    /// Apply right away when the plan has no warnings, no blocking issue and
    /// no file that needs a decision (for scripts). Otherwise the plan waits
    /// for review.
    #[serde(default)]
    pub apply: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ApplyInput {
    pub plan_id: String,
    /// Per-file choices by install path: `"overwrite" | "keep" | "kit" | "mine"
    /// | "merged" | "remove"`, or `{ "choice": "merged", "content": "…" }`.
    /// `claude-skills/<name>/` decides every file of that Claude Code skill
    /// folder at once (they must all take the same overwrite/keep choice).
    /// Files left out take the plan's `default`.
    #[serde(default)]
    pub decisions: Option<BTreeMap<String, DecisionInput>>,
    /// Workers the kit no longer declares (update) or declares (removal) to
    /// remove from the compose file. Never removed otherwise.
    #[serde(default)]
    pub remove_workers: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlanUpdateInput {
    /// Installed kit, `<author>/<kit>`.
    pub kit: String,
    /// Target version, tag or range (default: what the kit was installed with).
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct KitInput {
    /// Installed kit, `<author>/<kit>`.
    pub kit: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CheckUpdatesInput {
    /// Check only this installed kit (default: every installed kit).
    #[serde(default)]
    pub kit: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetInput {
    /// Installed kit, `<author>/<kit>`.
    pub kit: String,
    /// Also fetch the installed version's registry detail and README.
    #[serde(default)]
    pub registry: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlanIdInput {
    pub plan_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlanGetInput {
    pub plan_id: String,
    /// Include file bodies (`blobs` by sha256, `ours` and `merged` by path).
    #[serde(default)]
    pub contents: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct IgnoreInput {
    /// Installed kit, `<author>/<kit>`.
    pub kit: String,
    /// Version to skip in update checks.
    pub version: String,
    /// `false` takes the version back off the list (default `true`).
    #[serde(default)]
    pub ignore: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DiffInput {
    /// Installed kit, `<author>/<kit>`.
    pub kit: String,
    /// Install path from `directory::kits::get` (`agents/<id>.md`, `skills/…`,
    /// `claude-skills/…`).
    pub path: String,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListInput {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DiscardOutput {
    pub plan_id: String,
    pub discarded: bool,
}

/// Response of `directory::kits::check-updates`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CheckUpdatesOutput {
    pub checked_at: Option<String>,
    /// Installed kits with an update to offer.
    pub available: usize,
    pub kits: Vec<KitUpdateEntry>,
    /// Why the last check could not reach the registry, if it could not.
    pub error: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct KitUpdateEntry {
    pub kit: String,
    #[serde(flatten)]
    pub update: service::KitUpdate,
}

/// Response of `directory::kits::plan`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PlanGetOutput {
    pub plan: Plan,
    pub progress: Option<ApplyProgress>,
    /// File bodies the plan refers to; only with `contents=true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contents: Option<PlanContents>,
}

/// Response of `directory::kits::ignore`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct IgnoreOutput {
    pub kit: String,
    pub ignored_versions: Vec<String>,
}

/// The registry client, rebuilt only when `registry_url` or the engine version change so its blob
/// cache survives across calls.
#[derive(Default)]
pub(super) struct RegistryCell {
    state: Mutex<CellState>,
}

#[derive(Default)]
struct CellState {
    client: Option<(String, Option<String>, Arc<HttpKitRegistry>)>,
    /// The live engine version; only a successful read is kept.
    version: Option<String>,
    /// When the last read failed; the engine is not asked again for a while.
    failed_at: Option<std::time::Instant>,
}

/// How long a failed engine-version read is remembered before retrying.
const VERSION_RETRY_AFTER: Duration = Duration::from_secs(30);

/// The engine's version: the one of its own workers in the
/// `engine::workers::list` answer. A connected worker reports its runtime and
/// its version itself, but not its id: the engine gives each connection a UUID,
/// and its own workers have a name there.
fn engine_version(list: &Value) -> Option<String> {
    let rows = list.get("workers")?.as_array()?;
    let is_name = |id: &str| uuid::Uuid::parse_str(id).is_err();
    rows.iter()
        .filter(|row| row["runtime"] == "engine" && row["id"].as_str().is_some_and(is_name))
        .find_map(|row| row["version"].as_str())
        .map(String::from)
}

impl RegistryCell {
    pub(super) async fn client_for(
        &self,
        iii: &IIIClient,
        cfg: &SkillsConfig,
    ) -> Arc<HttpKitRegistry> {
        self.get_with(cfg, || async {
            let res = iii
                .call(CallRequest {
                    // Open to a sealed worker; `engine::health::check` is not.
                    function_id: "engine::workers::list".into(),
                    payload: json!({ "runtime": "engine" }),
                    action: None,
                    timeout_ms: Some(5_000),
                })
                .await;
            match res {
                Ok(v) => engine_version(&v),
                Err(e) => {
                    tracing::warn!(error = %e, "could not read the engine version; the registry will treat this iii as older than 0.26");
                    None
                }
            }
        })
        .await
    }

    async fn get_with<F, Fut>(&self, cfg: &SkillsConfig, load_version: F) -> Arc<HttpKitRegistry>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Option<String>>,
    {
        let need_fetch = {
            let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
            // A D521 means the engine may have been upgraded since the read.
            if st
                .client
                .as_ref()
                .is_some_and(|(_, _, r)| r.take_incompatible())
            {
                st.version = None;
                st.failed_at = None;
            }
            st.version.is_none()
                && st
                    .failed_at
                    .is_none_or(|t| t.elapsed() >= VERSION_RETRY_AFTER)
        };
        if need_fetch {
            let fetched = load_version().await;
            let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
            match fetched {
                Some(v) => {
                    st.version = Some(v);
                    st.failed_at = None;
                }
                None => st.failed_at = Some(std::time::Instant::now()),
            }
        }
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let version = st.version.clone();
        match &st.client {
            Some((base, v, reg)) if base == cfg.registry_base() && *v == version => reg.clone(),
            _ => {
                let reg = Arc::new(HttpKitRegistry::new(
                    cfg.registry_base(),
                    cfg.download_timeout_ms,
                    version.clone(),
                ));
                st.client = Some((cfg.registry_base().to_string(), version, reg.clone()));
                reg
            }
        }
    }
}

#[derive(Clone)]
struct Ctx {
    iii: Arc<IIIClient>,
    cfg: SharedConfig,
    cache: Arc<RegisteredWorkersCache>,
    registry: Arc<RegistryCell>,
    /// One apply at a time.
    apply_lock: Arc<tokio::sync::Mutex<()>>,
}

impl Ctx {
    fn env(&self) -> (Arc<SkillsConfig>, KitsEnv) {
        let cfg = self.cfg.load_full();
        let env = KitsEnv::from_config(&cfg);
        (cfg, env)
    }

    /// The registry client; reads the engine version on first use, so only
    /// functions that talk to the registry wait for it.
    async fn registry(&self, cfg: &SkillsConfig) -> Arc<HttpKitRegistry> {
        self.registry.client_for(&self.iii, cfg).await
    }

    async fn send_kits_change(&self, payload: Value) {
        events::send_change(&self.iii, events::KITS_ON_CHANGE, payload).await;
    }

    fn progress_emitter(
        &self,
        plan_id: String,
        kit: String,
    ) -> impl Fn(&ApplyProgress) + Send + Sync + use<> {
        let iii = self.iii.clone();
        let rt = tokio::runtime::Handle::current();
        move |progress: &ApplyProgress| {
            let payload = json!({
                "op": "progress",
                "plan_id": plan_id,
                "kit": kit,
                "steps": progress.steps,
                "error": progress.error,
            });
            let iii = iii.clone();
            rt.spawn(async move {
                events::send_change(&iii, events::KITS_ON_CHANGE, payload).await;
            });
        }
    }

    /// The change call of a new plan. `plan-update` and `remove` only plan, so
    /// they use this: the fx scan then declares none of an apply's writes.
    async fn announce_plan(&self, response: &KitPlanResponse) {
        if let Some(plan) = &response.plan {
            self.send_kits_change(json!({
                "op": "plan",
                "kit": plan.kit,
                "plan_id": plan.plan_id,
                "kind": plan.kind,
            }))
            .await;
        }
    }

    /// Read the installed workers again. When another operation holds the
    /// project, go on in the background until it ends, and then report the
    /// change of the skills list.
    async fn refresh_workers(&self, payload: Value) {
        if self.cache.ask(&self.iii).await == Asked::Busy {
            let ctx = self.clone();
            tokio::spawn(async move {
                if ctx.cache.ask_until_free(&ctx.iii).await == Asked::Answer {
                    events::send_change(&ctx.iii, events::SKILLS_ON_CHANGE, payload).await;
                }
            });
        }
    }

    /// Call the change functions after a plan was created or applied.
    async fn after(&self, response: &KitPlanResponse, cfg: &SkillsConfig) {
        match response.status {
            PlanStatus::Planned | PlanStatus::Replanned => self.announce_plan(response).await,
            PlanStatus::Applied => {
                let Some(report) = &response.report else {
                    return;
                };
                let moved: Vec<String> = report
                    .workers_added
                    .iter()
                    .chain(&report.workers_updated)
                    .cloned()
                    .collect();
                let payload = json!({ "op": "kit", "kit": report.kit, "plan_id": report.plan_id });
                // Before the events, so that a list they cause shows the workers.
                if !moved.is_empty() || !report.workers_removed.is_empty() {
                    self.refresh_workers(payload.clone()).await;
                }
                if report.agents_changed {
                    events::send_change(&self.iii, events::AGENTS_ON_CHANGE, payload.clone()).await;
                }
                if report.skills_changed {
                    events::send_change(&self.iii, events::SKILLS_ON_CHANGE, payload.clone()).await;
                }
                self.send_kits_change(json!({
                    "op": "apply",
                    "kit": report.kit,
                    "plan_id": report.plan_id,
                    "kind": report.kind,
                }))
                .await;
                if !moved.is_empty() {
                    self.download_worker_bundles(cfg.clone(), moved);
                }
                if report.kind != Some(PlanKind::Remove) {
                    self.check_kit_updates(report.kit.clone());
                }
            }
            PlanStatus::UpToDate => {}
        }
    }

    /// After an install or update, ask the registry right away whether a
    /// newer release already exists, so the list shows it without waiting
    /// for the 6-hour check.
    fn check_kit_updates(&self, kit: String) {
        let ctx = self.clone();
        tokio::spawn(async move {
            let (cfg, env) = ctx.env();
            let reg = ctx.registry(&cfg).await;
            match service::check_updates(&env, reg.as_ref(), Some(&kit)).await {
                Ok((_, true)) => {
                    ctx.send_kits_change(json!({ "op": "updates", "kit": kit }))
                        .await
                }
                Ok(_) => {}
                Err(e) => tracing::debug!(kit, error = %e, "kit update check after apply failed"),
            }
        });
    }

    /// What is left to install by itself (see [`crate::kits::auto`]). The
    /// base kit is a matter of the boot only (`base`): a `kits.lock` that
    /// changes under a running engine (a branch switched) never brings its
    /// files into the project.
    fn auto_jobs(
        &self,
        base: bool,
        settled: &BTreeSet<auto::Job>,
    ) -> Result<Vec<auto::Job>, String> {
        let (_, env) = self.env();
        let mut jobs = auto::jobs(&env, &env.read_lock()?);
        jobs.retain(|job| (base || *job != auto::Job::Base) && !settled.contains(job));
        Ok(jobs)
    }

    /// Do `jobs`. One that fails does not hold the others up; the answer is
    /// the last failure. `settled` gets the ones there is nothing for, not
    /// to ask again.
    async fn auto_install(
        &self,
        jobs: Vec<auto::Job>,
        settled: &mut BTreeSet<auto::Job>,
    ) -> Result<(), String> {
        let _guard = self.apply_lock.clone().lock_owned().await;
        let (cfg, env) = self.env();
        let mut answer = Ok(());
        for job in jobs {
            let reg = self.registry(&cfg).await;
            let compose = EngineCompose::new(self.iii.clone());
            match auto::run(&env, reg.as_ref(), &compose, &job, ApplyTiming::default()).await {
                Ok(auto::Outcome::Done(out)) => {
                    tracing::info!(kit = %out.kit, "{}", out.message);
                    self.after(&out, &cfg).await;
                }
                Ok(auto::Outcome::Nothing) => {
                    settled.insert(job);
                }
                Ok(auto::Outcome::Later) => {}
                Err(e) => answer = Err(format!("{}: {e}", job.kit())),
            }
        }
        answer
    }

    /// Look every minute at what is left to install by itself: a coding
    /// agent may appear on this machine, or a review that held a kit up may
    /// end. After a failure the wait doubles, up to an hour.
    async fn auto_install_loop(&self) {
        tokio::time::sleep(AUTO_INSTALL_AFTER).await;
        let mut base = true;
        let mut settled = BTreeSet::new();
        let mut wait = AUTO_INSTALL_EVERY;
        loop {
            let round = match self.auto_jobs(base, &settled) {
                Ok(jobs) => {
                    base = jobs.contains(&auto::Job::Base);
                    if jobs.is_empty() {
                        Ok(())
                    } else {
                        self.auto_install(jobs, &mut settled).await
                    }
                }
                Err(e) => Err(e),
            };
            let next = match round {
                Ok(()) => {
                    wait = AUTO_INSTALL_EVERY;
                    wait
                }
                Err(e) => {
                    let next = wait;
                    tracing::info!(error = %e, retry_in_s = next.as_secs(), "kit not installed by itself yet");
                    wait = (wait * 2).min(AUTO_INSTALL_MAX_WAIT);
                    next
                }
            };
            tokio::time::sleep(next).await;
        }
    }

    /// Workers a kit just added or moved get their own skills and profiles
    /// now (kit-owned profiles are skipped), rather than at the next boot
    /// reconcile.
    fn download_worker_bundles(&self, cfg: SkillsConfig, workers: Vec<String>) {
        let ctx = self.clone();
        tokio::spawn(async move {
            let spec = crate::sources::registry::VersionSpec::Tag("latest".into());
            let mut any = false;
            for worker in workers {
                match super::download::download_worker_skills(&cfg, &worker, &spec).await {
                    Ok(Some(_)) => any = true,
                    Ok(None) => {}
                    Err(e) => {
                        tracing::warn!(worker, error = %e, "worker bundle download after kit apply failed")
                    }
                }
            }
            if any {
                let payload = json!({ "op": "download", "source": "registry" });
                events::send_change(&ctx.iii, events::SKILLS_ON_CHANGE, payload.clone()).await;
                events::send_change(&ctx.iii, events::AGENTS_ON_CHANGE, payload).await;
            }
        });
    }
}

pub fn register(iii: &Arc<IIIClient>, cfg: &SharedConfig, cache: &Arc<RegisteredWorkersCache>) {
    let ctx = Ctx {
        iii: iii.clone(),
        cfg: cfg.clone(),
        cache: cache.clone(),
        registry: Arc::new(RegistryCell::default()),
        apply_lock: Arc::new(tokio::sync::Mutex::new(())),
    };

    let c = ctx.clone();
    iii.register_function(
        "directory::download-kit",
        RegisterFunction::new_async(move |req: DownloadKitInput| {
            let ctx = c.clone();
            async move {
                let (cfg, env) = ctx.env();
                let reg = ctx.registry(&cfg).await;
                let compose = EngineCompose::new(ctx.iii.clone());
                let _guard = if req.apply.unwrap_or(false) {
                    Some(ctx.apply_lock.clone().lock_owned().await)
                } else {
                    None
                };
                let emitter = ctx.progress_emitter(String::new(), req.kit.clone());
                let out = service::download_kit(
                    &env,
                    reg.as_ref(),
                    &compose,
                    &req.kit,
                    req.apply.unwrap_or(false),
                    ApplyTiming::default(),
                    &emitter,
                )
                .await
                .map_err(Error::Handler)?;
                ctx.after(&out, &cfg).await;
                Ok::<_, Error>(out)
            }
        })
        .description(
            "Plan the install of a kit — agent profiles, skills and registry workers published \
             as <author>/<kit>[@version|tag|range] — without writing anything; an installed \
             kit gets an update plan. The plan lists every file, collisions with existing \
             profiles (kit profiles win, with a warning), worker changes and the functions the \
             profiles preload. A kit's skills/claude-code/<name>/ folders are also copied to \
             the skills folders of the coding agents on this machine: Claude Code's \
             (claude_skills_folder, ~/.claude/skills) and the one the others read \
             (kit_agents_skills_folder, ~/.agents/skills). \
             Review it in the ADE (Agents & Skills → Kits) or apply it with \
             directory::kits::apply plan_id=…. apply=true applies at once only when the plan has \
             no warnings, blocks or pending decisions.",
        )
        .metadata(json!({"tool": {"label": "Download kit"}})),
    );

    let c = ctx.clone();
    iii.register_function(
        "directory::kits::apply",
        RegisterFunction::new_async(move |req: ApplyInput| {
            let ctx = c.clone();
            async move {
                let (cfg, env) = ctx.env();
                let reg = ctx.registry(&cfg).await;
                let compose = EngineCompose::new(ctx.iii.clone());
                let _guard = ctx.apply_lock.clone().lock_owned().await;
                let kit = store::load_plan(&env.plans_dir, &req.plan_id)
                    .ok()
                    .flatten()
                    .map(|r| r.plan.kit)
                    .unwrap_or_default();
                let emitter = ctx.progress_emitter(req.plan_id.clone(), kit);
                let out = service::run_apply(
                    &env,
                    reg.as_ref(),
                    &compose,
                    &req.plan_id,
                    &req.decisions.unwrap_or_default(),
                    &req.remove_workers.unwrap_or_default(),
                    ApplyTiming::default(),
                    &emitter,
                )
                .await
                .map_err(Error::Handler)?;
                ctx.after(&out, &cfg).await;
                Ok::<_, Error>(out)
            }
        })
        .description(
            "Apply a kit plan from directory::download-kit / plan-update / remove: re-checks the \
             project, downloads the kit (counted), adds or moves its workers through Compose, \
             writes the files atomically and records kits.lock last. decisions maps install \
             paths to overwrite|keep|kit|mine|merged|remove (or {choice: merged, content}); \
             claude-skills/<name>/ or agents-skills/<name>/ decides a whole skill folder of \
             the coding agents; files left out \
             take the plan's default. If the project changed since the plan, \
             nothing is applied and a fresh plan comes back (status replanned).",
        )
        .metadata(json!({"tool": {"label": "Apply kit plan"}})),
    );

    let c = ctx.clone();
    iii.register_function(
        "directory::kits::plan-update",
        RegisterFunction::new_async(move |req: PlanUpdateInput| {
            let ctx = c.clone();
            async move {
                let (cfg, env) = ctx.env();
                let reg = ctx.registry(&cfg).await;
                let compose = EngineCompose::new(ctx.iii.clone());
                let out = service::plan_update(
                    &env,
                    reg.as_ref(),
                    &compose,
                    &req.kit,
                    req.version.as_deref(),
                )
                .await
                .map_err(Error::Handler)?;
                ctx.announce_plan(&out).await;
                Ok::<_, Error>(out)
            }
        })
        .description(
            "Plan the update of an installed kit to `version` (default: the newest release \
             matching what it was installed with). Files you edited are merged three-way; \
             conflicts need a decision before directory::kits::apply.",
        )
        .metadata(json!({"tool": {"label": "Plan kit update"}})),
    );

    let c = ctx.clone();
    iii.register_function(
        "directory::kits::check-updates",
        RegisterFunction::new_async(move |req: CheckUpdatesInput| {
            let ctx = c.clone();
            async move {
                let (cfg, env) = ctx.env();
                let reg = ctx.registry(&cfg).await;
                let (cache, changed) =
                    service::check_updates(&env, reg.as_ref(), req.kit.as_deref())
                        .await
                        .map_err(Error::Handler)?;
                if changed {
                    ctx.send_kits_change(json!({ "op": "updates" })).await;
                }
                Ok::<_, Error>(updates_output(&cache))
            }
        })
        .description(
            "Ask the registry whether installed kits (or one) have a newer release matching \
             what they were installed with. Ignored versions are skipped. Also runs at boot and \
             every 6 hours.",
        )
        .metadata(json!({"tool": {"label": "Check kit updates"}})),
    );

    let c = ctx.clone();
    iii.register_function(
        "directory::kits::list",
        RegisterFunction::new_async(move |_req: ListInput| {
            let ctx = c.clone();
            async move {
                let (_cfg, env) = ctx.env();
                service::installed_kits(&env).map_err(Error::Handler)
            }
        })
        .description(
            "Installed kits (version, file states, worker ranges, available update) and the \
             plans waiting for review. `attention` counts both.",
        ),
    );

    let c = ctx.clone();
    iii.register_function(
        "directory::kits::get",
        RegisterFunction::new_async(move |req: GetInput| {
            let ctx = c.clone();
            async move {
                let (cfg, env) = ctx.env();
                let reg = ctx.registry(&cfg).await;
                service::kit_detail(&env, reg.as_ref(), &req.kit, req.registry.unwrap_or(false))
                    .await
                    .map_err(Error::Handler)
            }
        })
        .description(
            "One installed kit: every file with its state (intact, edited, missing, skipped), \
             its workers as Compose has them, and with registry=true the installed version's \
             detail and README.",
        ),
    );

    let c = ctx.clone();
    iii.register_function(
        "directory::kits::remove",
        RegisterFunction::new_async(move |req: KitInput| {
            let ctx = c.clone();
            async move {
                let (_cfg, env) = ctx.env();
                let compose = EngineCompose::new(ctx.iii.clone());
                let out = service::plan_remove(&env, &compose, &req.kit)
                    .await
                    .map_err(Error::Handler)?;
                ctx.announce_plan(&out).await;
                Ok::<_, Error>(out)
            }
        })
        .description(
            "Plan the removal of an installed kit: its files (edited ones are kept unless \
             chosen) and, only if ticked in apply's remove_workers, its workers. Apply with \
             directory::kits::apply.",
        )
        .metadata(json!({"tool": {"label": "Plan kit removal"}})),
    );

    let c = ctx.clone();
    iii.register_function(
        "directory::kits::discard",
        RegisterFunction::new_async(move |req: PlanIdInput| {
            let ctx = c.clone();
            async move {
                let (_cfg, env) = ctx.env();
                let kit = store::load_plan(&env.plans_dir, &req.plan_id)
                    .ok()
                    .flatten()
                    .map(|r| r.plan.kit);
                let discarded = service::discard(&env, &req.plan_id).map_err(Error::Handler)?;
                if discarded {
                    ctx.send_kits_change(
                        json!({ "op": "discard", "plan_id": req.plan_id, "kit": kit }),
                    )
                    .await;
                }
                Ok::<_, Error>(DiscardOutput {
                    plan_id: req.plan_id,
                    discarded,
                })
            }
        })
        .description("Discard a pending kit plan."),
    );

    let c = ctx.clone();
    iii.register_function(
        "directory::kits::plan",
        RegisterFunction::new_async(move |req: PlanGetInput| {
            let ctx = c.clone();
            async move {
                let (_cfg, env) = ctx.env();
                let record = store::load_plan(&env.plans_dir, &req.plan_id)
                    .map_err(Error::Handler)?
                    .ok_or_else(|| {
                        Error::Handler(format!(
                            "D512 not_found: plan {:?} does not exist (applied, discarded or expired). \
                             Next: call directory::kits::list to see pending plans.",
                            req.plan_id
                        ))
                    })?;
                // Bodies only: who used the Claude Code folders, and the
                // backups an earlier attempt made, are the apply's.
                let mut contents = record.contents;
                contents.claude_owners.clear();
                let mut progress = record.progress;
                if let Some(p) = progress.as_mut() {
                    p.backups.clear();
                }
                Ok::<_, Error>(PlanGetOutput {
                    contents: req.contents.unwrap_or(false).then_some(contents),
                    plan: record.plan,
                    progress,
                })
            }
        })
        .description(
            "Read a pending kit plan, with contents=true the file bodies it refers to (kit \
             blobs by sha256, local files and merge results by install path).",
        ),
    );

    let c = ctx.clone();
    iii.register_function(
        "directory::kits::ignore",
        RegisterFunction::new_async(move |req: IgnoreInput| {
            let ctx = c.clone();
            async move {
                let (_cfg, env) = ctx.env();
                let mut lock = env.read_lock().map_err(Error::Handler)?;
                crate::kits::apply::set_ignored(
                    &mut lock,
                    &req.kit,
                    &req.version,
                    req.ignore.unwrap_or(true),
                )
                .map_err(Error::Handler)?;
                lock.write_lock_file(&env.lock_path)
                    .map_err(Error::Handler)?;
                let ignored = lock.kits[&req.kit].ignored_versions.clone();
                // Ignoring the version an update plan targets retires the plan.
                if req.ignore.unwrap_or(true) {
                    for record in store::for_kit(&env.plans_dir, &req.kit, chrono::Utc::now()) {
                        if record.plan.kind == PlanKind::Update
                            && record.plan.to.as_deref() == Some(req.version.as_str())
                        {
                            let _ = store::delete_plan(&env.plans_dir, &record.plan.plan_id);
                        }
                    }
                }
                // Re-filter the cached check so the badge follows at once.
                let mut cache = service::read_updates(&env);
                if let Some(update) = cache.kits.get_mut(&req.kit) {
                    if req.ignore.unwrap_or(true)
                        && update.available.as_deref() == Some(req.version.as_str())
                    {
                        update.ignored = update.available.take();
                        update.major = false;
                    } else if !req.ignore.unwrap_or(true)
                        && update.ignored.as_deref() == Some(req.version.as_str())
                    {
                        update.available = update.ignored.take();
                    }
                    if let Ok(bytes) = serde_json::to_vec_pretty(&cache) {
                        let _ = crate::sources::write_file_atomic(&env.updates_cache, &bytes)
                            .fx::<Write<ProjectFolder>>();
                    }
                }
                ctx.send_kits_change(json!({ "op": "updates", "kit": req.kit }))
                    .await;
                Ok::<_, Error>(IgnoreOutput {
                    kit: req.kit,
                    ignored_versions: ignored,
                })
            }
        })
        .description(
            "Skip (or, with ignore=false, stop skipping) one version of an installed kit in \
             update checks; recorded in kits.lock ignored_versions.",
        ),
    );

    let c = ctx.clone();
    iii.register_function(
        "directory::kits::diff",
        RegisterFunction::new_async(move |req: DiffInput| {
            let ctx = c.clone();
            async move {
                let (cfg, env) = ctx.env();
                let reg = ctx.registry(&cfg).await;
                service::file_sides(&env, reg.as_ref(), &req.kit, &req.path)
                    .await
                    .map_err(Error::Handler)
            }
        })
        .description(
            "The two sides of an installed kit file: `base` (what the kit installed, from the \
             registry) and `local` (the file on disk), for a \"view my changes\" diff.",
        ),
    );

    // What installs by itself, in a project Compose runs. `auto_download: false`
    // turns it off, like the workers' own skills (a restart applies it).
    if cfg.load().auto_download && crate::kits::paths::compose_file().is_file() {
        let c = ctx.clone();
        tokio::spawn(async move { c.auto_install_loop().await });
    }

    // Update checks: shortly after boot, then every 6 hours.
    let c = ctx;
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(15)).await;
        loop {
            let (cfg, env) = c.env();
            let reg = c.registry(&cfg).await;
            if env.read_lock().map(|l| !l.kits.is_empty()).unwrap_or(false) {
                match service::check_updates(&env, reg.as_ref(), None).await {
                    Ok((_, true)) => c.send_kits_change(json!({ "op": "updates" })).await,
                    Ok(_) => {}
                    Err(e) => tracing::debug!(error = %e, "kit update check failed"),
                }
            }
            tokio::time::sleep(UPDATE_CHECK_EVERY).await;
        }
    });
}

fn updates_output(cache: &service::UpdatesCache) -> CheckUpdatesOutput {
    CheckUpdatesOutput {
        checked_at: cache.checked_at.clone(),
        available: cache
            .kits
            .values()
            .filter(|u| u.available.is_some())
            .count(),
        kits: cache
            .kits
            .iter()
            .map(|(kit, update)| KitUpdateEntry {
                kit: kit.clone(),
                update: update.clone(),
            })
            .collect(),
        error: cache.error.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_version_is_the_one_of_an_engine_worker() {
        let list = json!({ "workers": [
            { "id": uuid::Uuid::new_v4(), "runtime": "node", "version": "1.2.3" },
            { "id": uuid::Uuid::new_v4(), "runtime": "engine", "version": "9.9.9" },
            { "id": "iii-observability", "runtime": "engine", "version": "0.28.0" },
        ] });
        assert_eq!(engine_version(&list).as_deref(), Some("0.28.0"));
        assert_eq!(engine_version(&json!({ "workers": [] })), None);
        assert_eq!(engine_version(&json!({})), None);
    }
    use crate::kits::registry::KitRegistry;
    use crate::kits::service::{FileSides, KitInfo, KitsListing};

    #[tokio::test]
    async fn registry_cell_retries_a_failed_version_read() {
        let cell = RegistryCell::default();
        let cfg = SkillsConfig::default();
        let first = cell.get_with(&cfg, || async { None }).await;
        // inside the retry window the engine is not asked again
        let again = cell
            .get_with(&cfg, || async { panic!("must not refetch") })
            .await;
        assert!(Arc::ptr_eq(&first, &again));
        cell.state.lock().unwrap().failed_at =
            Some(std::time::Instant::now() - VERSION_RETRY_AFTER - Duration::from_secs(1));
        let ok = cell
            .get_with(&cfg, || async { Some("0.26.0".to_string()) })
            .await;
        assert!(!Arc::ptr_eq(&first, &ok), "client rebuilt with the version");
        assert_eq!(ok.iii_version(), Some("0.26.0"));
        assert_eq!(first.iii_version(), None);
    }

    #[tokio::test]
    async fn registry_cell_rereads_the_version_after_d521() {
        use wiremock::matchers::method;
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(409).set_body_json(json!({
                "error": "needs 0.26.0", "code": "incompatible_engine"
            })))
            .mount(&server)
            .await;
        let cell = RegistryCell::default();
        let cfg = SkillsConfig {
            registry_url: server.uri(),
            ..Default::default()
        };
        let old = cell
            .get_with(&cfg, || async { Some("0.25.1".to_string()) })
            .await;
        assert!(
            old.detail("a/k", "latest")
                .await
                .unwrap_err()
                .starts_with("D521")
        );
        let new = cell
            .get_with(&cfg, || async { Some("0.26.0".to_string()) })
            .await;
        assert_eq!(new.iii_version(), Some("0.26.0"));
    }

    /// The interface boot smoke rejects the permissive `AnyValue` schema an
    /// untyped `serde_json::Value` response produces, so every kit function
    /// answers with a type that derives `JsonSchema`.
    #[test]
    fn kit_responses_have_typed_schemas() {
        let schemas = [
            ("KitPlanResponse", schemars::schema_for!(KitPlanResponse)),
            (
                "CheckUpdatesOutput",
                schemars::schema_for!(CheckUpdatesOutput),
            ),
            ("KitsListing", schemars::schema_for!(KitsListing)),
            ("KitInfo", schemars::schema_for!(KitInfo)),
            ("DiscardOutput", schemars::schema_for!(DiscardOutput)),
            ("PlanGetOutput", schemars::schema_for!(PlanGetOutput)),
            ("IgnoreOutput", schemars::schema_for!(IgnoreOutput)),
            ("FileSides", schemars::schema_for!(FileSides)),
        ];
        for (name, schema) in schemas {
            let schema = serde_json::to_value(schema).expect("schema serializes");
            assert!(
                schema.get("type").is_some() || schema.get("properties").is_some(),
                "{name}: untyped response schema {schema}"
            );
        }
    }
}
