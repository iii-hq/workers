//! End-to-end kit flows against an in-memory registry and Compose: plan
//! building, collision classification, three-way merges, apply ordering,
//! idempotent retries, stale plans, removal and update checks.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};

use super::apply::{ApplyTiming, DecisionInput};
use super::auto;
use super::claude;
use super::compose::ComposeControl;
use super::lock::{FileState, KitsLock, sha256_hex};
use super::origin::SourceKind;
use super::plan::{Change, Decision, FileTarget, KitsEnv, LocalState, PlanKind, WorkerAction};
use super::registry::{
    AgentEntry, Author, Deprecation, KitDetail, KitFile, KitFiles, KitFunction, KitRegistry,
    KitVersion, KitVersions, KitWorker, SkillEntry, UpdateAnswer, UpdateQuery,
};
use super::service::{self, PlanStatus};
use super::store;

const KIT: &str = "acme/team";

// ───────────────────────── fixtures ──────────────────────────────────

struct Version {
    files: Vec<(String, String)>,
    workers: Vec<(String, String, String)>,
    deprecated: bool,
}

#[derive(Default)]
struct MockRegistry {
    /// The one kit it serves; empty: [`KIT`].
    id: String,
    /// Files someone else writes while the next download runs.
    meanwhile: Mutex<Vec<(PathBuf, String)>>,
    versions: Mutex<BTreeMap<String, Version>>,
    log: Arc<Mutex<Vec<String>>>,
    updates: Mutex<Vec<UpdateAnswer>>,
    /// `blob` requests, kept apart from `log` (which tests count).
    blob_calls: Mutex<usize>,
    /// What every worker has a build for; empty: the registry doesn't say.
    targets: Vec<String>,
}

fn frontmatter_field(content: &str, key: &str) -> Option<String> {
    let (fm, _) = crate::fs_source::split_frontmatter(content);
    let value: serde_yaml_ng::Value = serde_yaml_ng::from_str(fm?).ok()?;
    value.get(key).and_then(|v| v.as_str()).map(str::to_string)
}

fn frontmatter_list(content: &str, key: &str) -> Vec<String> {
    let (fm, _) = crate::fs_source::split_frontmatter(content);
    let Some(fm) = fm else { return vec![] };
    let value: serde_yaml_ng::Value = serde_yaml_ng::from_str(fm).unwrap_or_default();
    value
        .get(key)
        .and_then(|v| v.as_sequence())
        .map(|s| {
            s.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

impl MockRegistry {
    fn id(&self) -> &str {
        if self.id.is_empty() { KIT } else { &self.id }
    }

    fn publish(&self, version: &str, files: &[(&str, &str)], workers: &[(&str, &str, &str)]) {
        self.versions.lock().unwrap().insert(
            version.to_string(),
            Version {
                files: files
                    .iter()
                    .map(|(p, c)| (p.to_string(), c.to_string()))
                    .collect(),
                workers: workers
                    .iter()
                    .map(|(n, r, v)| (n.to_string(), r.to_string(), v.to_string()))
                    .collect(),
                deprecated: false,
            },
        );
    }

    fn deprecate(&self, version: &str) {
        self.versions
            .lock()
            .unwrap()
            .get_mut(version)
            .unwrap()
            .deprecated = true;
    }

    fn latest(&self) -> Option<String> {
        self.versions
            .lock()
            .unwrap()
            .keys()
            .filter_map(|v| semver::Version::parse(v).ok())
            .max()
            .map(|v| v.to_string())
    }

    fn build_detail(&self, version: &str) -> Option<KitDetail> {
        let versions = self.versions.lock().unwrap();
        let v = versions.get(version)?;
        let agents = v
            .files
            .iter()
            .filter(|(p, _)| p.starts_with("agents/"))
            .map(|(p, c)| AgentEntry {
                id: p
                    .trim_start_matches("agents/")
                    .trim_end_matches(".md")
                    .to_string(),
                path: p.clone(),
                sha256: sha256_hex(c.as_bytes()),
                name: frontmatter_field(c, "name"),
                model: frontmatter_field(c, "model"),
                functions: frontmatter_list(c, "functions"),
                skills: frontmatter_list(c, "skills"),
                ..Default::default()
            })
            .collect();
        let skills = v
            .files
            .iter()
            .filter(|(p, _)| p.starts_with("skills/"))
            .map(|(p, c)| SkillEntry {
                id: super::paths::skill_id_for_source(self.id(), p).unwrap(),
                path: p.clone(),
                sha256: sha256_hex(c.as_bytes()),
                ..Default::default()
            })
            .collect();
        Some(KitDetail {
            id: self.id().into(),
            author: Author {
                handle: "acme".into(),
                name: Some("Acme".into()),
                verified: true,
            },
            name: "team".into(),
            version: version.to_string(),
            notes: Some(format!("notes for {version}")),
            deprecation: v.deprecated.then(|| Deprecation {
                message: Some("use acme/team2".into()),
                replaced_by: Some("acme/team2".into()),
            }),
            workers: v
                .workers
                .iter()
                .map(|(n, r, res)| KitWorker {
                    name: n.clone(),
                    range: r.clone(),
                    resolved: Some(res.clone()),
                    kind: Some("binary".into()),
                    ..Default::default()
                })
                .collect(),
            agents,
            skills,
            ..Default::default()
        })
    }

    fn build_files(&self, version: &str) -> Option<KitFiles> {
        let versions = self.versions.lock().unwrap();
        let v = versions.get(version)?;
        Some(KitFiles {
            version: version.to_string(),
            files: v
                .files
                .iter()
                .map(|(p, c)| KitFile {
                    path: p.clone(),
                    kind: None,
                    sha256: sha256_hex(c.as_bytes()),
                    size_bytes: None,
                    content: c.clone(),
                })
                .collect(),
            workers: vec![],
        })
    }
}

#[async_trait]
impl KitRegistry for MockRegistry {
    async fn detail(&self, kit: &str, version: &str) -> Result<Option<KitDetail>, String> {
        if kit != self.id() {
            return Ok(None);
        }
        let version = if version == "latest" {
            match self.latest() {
                Some(v) => v,
                None => return Ok(None),
            }
        } else {
            version.to_string()
        };
        Ok(self.build_detail(&version))
    }
    async fn worker_targets(&self, _worker: &str, _version: &str) -> Result<Vec<String>, String> {
        Ok(self.targets.clone())
    }
    async fn versions(&self, _kit: &str) -> Result<Option<KitVersions>, String> {
        Ok(Some(KitVersions {
            release_tags: BTreeMap::new(),
            versions: self
                .versions
                .lock()
                .unwrap()
                .keys()
                .map(|v| KitVersion {
                    version: v.clone(),
                    ..Default::default()
                })
                .collect(),
        }))
    }
    async fn files(&self, _kit: &str, version: &str) -> Result<KitFiles, String> {
        self.build_files(version)
            .ok_or_else(|| "no such version".into())
    }
    async fn download(&self, _kit: &str, version: &str, ci: bool) -> Result<KitFiles, String> {
        self.log
            .lock()
            .unwrap()
            .push(format!("download {version} ci={ci}"));
        for (path, text) in self.meanwhile.lock().unwrap().drain(..) {
            write(&path, &text);
        }
        self.build_files(version)
            .ok_or_else(|| "no such version".into())
    }
    async fn compare(
        &self,
        _kit: &str,
        _from: &str,
        _to: &str,
    ) -> Result<Option<super::registry::KitCompare>, String> {
        Ok(None)
    }
    async fn functions(&self, _kit: &str, _version: &str) -> Result<Vec<KitFunction>, String> {
        Ok(vec![KitFunction {
            id: "kanban::ticket::create".into(),
            used_by: vec!["planner".into()],
            status: Some("ok".into()),
            worker: Some("kanban".into()),
            ..Default::default()
        }])
    }
    async fn readme(&self, _kit: &str, _version: &str) -> Result<Option<String>, String> {
        Ok(Some("# team\n".into()))
    }
    async fn updates(&self, _queries: &[UpdateQuery]) -> Result<Vec<UpdateAnswer>, String> {
        Ok(self.updates.lock().unwrap().clone())
    }
    async fn blob(&self, sha: &str) -> Result<Option<String>, String> {
        *self.blob_calls.lock().unwrap() += 1;
        let versions = self.versions.lock().unwrap();
        Ok(versions
            .values()
            .flat_map(|v| v.files.iter())
            .find(|(_, c)| sha256_hex(c.as_bytes()) == sha)
            .map(|(_, c)| c.clone()))
    }
}

struct MockCompose {
    available: bool,
    fail_add: Mutex<bool>,
    log: Arc<Mutex<Vec<String>>>,
    /// Checked when `compose::add` runs: nothing may be written yet.
    watch: Vec<PathBuf>,
    present_at_add: Mutex<Vec<bool>>,
    ops: Mutex<BTreeMap<String, &'static str>>,
    /// Runs once when `compose::remove` is called: something that happens
    /// while the apply is busy with workers.
    on_remove: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// The same for `compose::add`.
    on_add: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl MockCompose {
    fn new(log: Arc<Mutex<Vec<String>>>, watch: Vec<PathBuf>) -> Self {
        Self {
            available: true,
            fail_add: Mutex::new(false),
            log,
            watch,
            present_at_add: Mutex::new(vec![]),
            ops: Mutex::new(BTreeMap::new()),
            on_remove: Mutex::new(None),
            on_add: Mutex::new(None),
        }
    }
}

#[async_trait]
impl ComposeControl for MockCompose {
    async fn available(&self) -> Result<(), String> {
        if self.available {
            Ok(())
        } else {
            Err("function_not_found".into())
        }
    }
    async fn add(&self, workers: Vec<Value>, operation_id: &str) -> Result<String, String> {
        self.log.lock().unwrap().push(format!(
            "compose::add {}",
            serde_json::to_string(&workers).unwrap()
        ));
        let present = self.watch.iter().any(|p| p.exists());
        self.present_at_add.lock().unwrap().push(present);
        if let Some(hook) = self.on_add.lock().unwrap().take() {
            hook();
        }
        let status = if *self.fail_add.lock().unwrap() {
            "failed"
        } else {
            "succeeded"
        };
        self.ops
            .lock()
            .unwrap()
            .insert(operation_id.to_string(), status);
        Ok(operation_id.to_string())
    }
    async fn remove(&self, containers: Vec<String>, operation_id: &str) -> Result<String, String> {
        self.log
            .lock()
            .unwrap()
            .push(format!("compose::remove {}", containers.join(",")));
        if let Some(hook) = self.on_remove.lock().unwrap().take() {
            hook();
        }
        self.ops
            .lock()
            .unwrap()
            .insert(operation_id.to_string(), "succeeded");
        Ok(operation_id.to_string())
    }
    async fn operation(&self, operation_id: &str) -> Result<(String, String), String> {
        let status = self
            .ops
            .lock()
            .unwrap()
            .get(operation_id)
            .copied()
            .unwrap_or("running");
        let detail = if status == "failed" {
            "kanban failed to start"
        } else {
            "all requested workers are ready"
        };
        Ok((status.to_string(), detail.to_string()))
    }
}

struct Project {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    env: KitsEnv,
    registry: MockRegistry,
    compose: MockCompose,
    log: Arc<Mutex<Vec<String>>>,
}

fn project() -> Project {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let env = KitsEnv {
        agents_folder: root.join("agents"),
        global_agent_roots: vec![root.join("home-agents")],
        skills_folder: root.join("skills"),
        claude_skills_folder: Some(root.join("home/.claude/skills")),
        agents_skills_folder: None,
        agents_readers: Vec::new(),
        lock_path: root.join("kits.lock"),
        compose_file: root.join("worker-compose.yaml"),
        plans_dir: root.join(".iii/directory/kit-plans"),
        updates_cache: root.join(".iii/directory/kit-updates.json"),
        registry_base: "https://api.workers.iii.dev".into(),
        registry_web: None,
        ci: false,
    };
    std::fs::create_dir_all(&env.agents_folder).unwrap();
    std::fs::create_dir_all(&env.skills_folder).unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let registry = MockRegistry {
        log: log.clone(),
        ..Default::default()
    };
    let compose = MockCompose::new(
        log.clone(),
        vec![root.join("kits.lock"), root.join("agents/planner.md")],
    );
    Project {
        _tmp: tmp,
        root,
        env,
        registry,
        compose,
        log,
    }
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

const PLANNER_V1: &str =
    "---\nname: Planner\nmodel: sonnet\nfunctions: [kanban::ticket::create]\n---\nPlan features.\n";
const PLANNER_V2: &str = "---\nname: Planner\nmodel: opus\nfunctions: [kanban::ticket::create, github::pr::create]\n---\nPlan features.\nOpen PRs.\n";
const REVIEWER: &str = "---\nname: Reviewer\n---\nReview the kit way.\n";
const FLOW_V1: &str = "# Flow\n\nStep one.\nStep two.\nStep three.\n";
const FLOW_V2: &str = "# Flow\n\nStep one.\nStep two (kit).\nStep three.\n";
const TRIAGE_V2: &str = "# Triage\n\nSort it.\n";
const LEGACY: &str = "# Legacy\n";

fn publish_v1(p: &Project) {
    p.registry.publish(
        "1.0.0",
        &[
            ("agents/planner.md", PLANNER_V1),
            ("agents/reviewer.md", REVIEWER),
            ("skills/tickets/flow.md", FLOW_V1),
            ("skills/legacy/old.md", LEGACY),
        ],
        &[("kanban", "^1.4", "1.6.1")],
    );
}

fn publish_v2(p: &Project) {
    p.registry.publish(
        "1.1.0",
        &[
            ("agents/planner.md", PLANNER_V2),
            ("agents/reviewer.md", REVIEWER),
            ("skills/tickets/flow.md", FLOW_V2),
            ("skills/tickets/triage.md", TRIAGE_V2),
        ],
        &[("kanban", "^1.6", "1.6.1"), ("github", "^2.0", "2.0.3")],
    );
}

/// A kanban worker whose bundle wrote `agents/reviewer.md` (marker records it).
fn kanban_shipped_reviewer(p: &Project, content: &str) {
    write(&p.env.agents_folder.join("reviewer.md"), content);
    write(
        &p.env.skills_folder.join("kanban/.iii-skill-complete"),
        &json!({
            "worker": "kanban", "source": "registry", "tag_or_version": "latest",
            "schema": 2, "version": "1.6.1",
            "agents": { "reviewer": sha256_hex(content.as_bytes()) }
        })
        .to_string(),
    );
}

fn compose_declares(p: &Project, kanban_selector: &str, kanban_resolved: &str) {
    write(
        &p.env.compose_file,
        &format!(
            "containers:\n  kanban:\n    worker: package://api.workers.iii.dev/kanban\n    version: \"{kanban_selector}\"\n"
        ),
    );
    write(
        &p.root.join("worker-compose.lock"),
        &format!(
            "version: 1\ncontainers:\n  kanban:\n    worker: package://api.workers.iii.dev/kanban\n    requested: \"{kanban_selector}\"\n    resolved:\n      name: kanban\n      version: {kanban_resolved}\n"
        ),
    );
}

fn timing() -> ApplyTiming {
    ApplyTiming {
        poll: Duration::from_millis(1),
        deadline: Duration::from_secs(5),
    }
}

fn noop(_: &super::store::ApplyProgress) {}

async fn plan_download(p: &Project, kit: &str) -> super::service::KitPlanResponse {
    service::download_kit(&p.env, &p.registry, &p.compose, kit, false, timing(), &noop)
        .await
        .unwrap()
}

async fn apply(
    p: &Project,
    plan_id: &str,
    decisions: BTreeMap<String, DecisionInput>,
) -> Result<super::service::KitPlanResponse, String> {
    service::run_apply(
        &p.env,
        &p.registry,
        &p.compose,
        plan_id,
        &decisions,
        &[],
        timing(),
        &noop,
    )
    .await
}

// ───────────────────────── install ───────────────────────────────────

#[tokio::test]
async fn install_plan_shared_worker_downgrades() {
    let p = project();
    p.registry.publish(
        "1.0.0",
        &[],
        &[("github", "^0.5.0", "0.5.2"), ("fp", "^0.3.0", "0.3.1")],
    );
    let mut detail = p.registry.build_detail("1.0.0").unwrap();
    detail.id = "tacoda/ghola".into();
    let mut lock = KitsLock::default();
    let workflow: super::lock::LockedKit = serde_json::from_value(json!({
        "requested": "latest", "version": "1.0.0", "installed_at": "2026-01-01T00:00:00Z",
        "workers": {"github": ">=0.6.1", "fp": ">=0.4.3"}
    }))
    .unwrap();
    lock.kits.insert("iii/workflow".into(), workflow.clone());
    lock.kits.insert(detail.id.clone(), workflow);
    let mut view = super::plan::LocalView::load(&p.env, &lock, true);
    for (name, version) in [("github", "0.6.1"), ("fp", "0.4.3")] {
        view.declared.insert(
            name.into(),
            super::compose::DeclaredWorker {
                container: name.into(),
                package: name.into(),
                resolved: Some(version.into()),
                selector: None,
                path: false,
            },
        );
    }
    let (plan, _) =
        super::plan::build_install_plan(&view, &p.registry, &detail, "latest", chrono::Utc::now())
            .await
            .unwrap();
    assert!(plan.blocking.is_empty());
    assert_eq!(plan.warnings.len(), 2);
    for (name, target, range) in [("github", "0.5.2", ">=0.6.1"), ("fp", "0.3.1", ">=0.4.3")] {
        assert!(plan.warnings.iter().any(|issue| {
            issue.code == "shared_worker_downgrade"
                && issue.path.is_none()
                && [name, target, "iii/workflow", range]
                    .iter()
                    .all(|s| issue.message.contains(*s))
        }));
    }
}

#[tokio::test]
async fn download_of_installed_kit_warns_only_for_incompatible_shared_downgrades() {
    let p = project();
    compose_declares(&p, "^2", "2.0.0");
    let mut lock = KitsLock::default();
    for (kit, range) in [
        (KIT, "^2"),
        ("other/strict", ">=2"),
        ("other/flexible", ">=1"),
    ] {
        lock.kits.insert(
            kit.into(),
            serde_json::from_value(json!({
                "requested": "latest", "version": "1.0.0", "installed_at": "2026-01-01T00:00:00Z",
                "workers": {"kanban": range}
            }))
            .unwrap(),
        );
    }
    lock.write(&p.env.lock_path).unwrap();
    p.registry
        .publish("1.1.0", &[], &[("kanban", "^1", "1.5.0")]);

    let plan = plan_download(&p, "acme/team@1.1.0").await.plan.unwrap();
    assert_eq!(plan.kind, PlanKind::Update);
    assert!(plan.blocking.is_empty());
    assert_eq!(plan.warnings.len(), 1);
    assert_eq!(plan.warnings[0].code, "shared_worker_downgrade");
    assert!(plan.warnings[0].message.contains("other/strict"));
}

#[tokio::test]
async fn install_plan_shared_worker_skips_unconfirmed_conflicts() {
    let p = project();
    p.registry
        .publish("1.0.0", &[], &[("kanban", "^1", "1.5.0")]);
    let mut detail = p.registry.build_detail("1.0.0").unwrap();
    compose_declares(&p, "2.0.0", "2.0.0");
    for (installed, target, range) in [
        (Some("2.0.0"), Some("1.5.0"), ">=1"),
        (Some("2.0.0"), Some("1.5.0"), "unknown"),
        (Some("2.0.0"), None, ">=2"),
        (Some("2.0.0"), Some("unknown"), ">=2"),
        (None, Some("1.5.0"), ">=2"),
        (Some("unknown"), Some("1.5.0"), ">=2"),
        (Some("1.8.0"), Some("1.5.0"), ">=1.8"),
        (Some("0.9.0"), Some("1.5.0"), "<1"),
    ] {
        let mut lock = KitsLock::default();
        lock.kits.insert(
            "other/kit".into(),
            serde_json::from_value(json!({
                "requested": "latest", "version": "1.0.0", "installed_at": "2026-01-01T00:00:00Z",
                "workers": {"kanban": range}
            }))
            .unwrap(),
        );
        let mut view = super::plan::LocalView::load(&p.env, &lock, true);
        view.declared.get_mut("kanban").unwrap().resolved = installed.map(String::from);
        detail.workers[0].resolved = target.map(String::from);
        let (plan, _) = super::plan::build_install_plan(
            &view,
            &p.registry,
            &detail,
            "latest",
            chrono::Utc::now(),
        )
        .await
        .unwrap();
        assert!(plan.warnings.is_empty(), "{installed:?} {target:?} {range}");
    }
}

#[tokio::test]
async fn install_plan_classifies_collisions_and_workers() {
    let p = project();
    publish_v1(&p);
    kanban_shipped_reviewer(&p, "---\nname: Reviewer\n---\nReview the kanban way.\n");
    compose_declares(&p, "1.5.2", "1.5.2");

    let out = plan_download(&p, KIT).await;
    assert_eq!(out.status, PlanStatus::Planned);
    let plan = out.plan.unwrap();
    assert_eq!(plan.kind, PlanKind::Install);
    assert_eq!(plan.to.as_deref(), Some("1.0.0"));
    assert_eq!(plan.requested, "latest");
    assert!(
        plan.registry_url.ends_with("/kits/acme/team"),
        "{}",
        plan.registry_url
    );

    // Profiles first, then skills, all added.
    let paths: Vec<&str> = plan.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        vec![
            "agents/planner.md",
            "agents/reviewer.md",
            "skills/acme/team/legacy/old.md",
            "skills/acme/team/tickets/flow.md"
        ]
    );
    assert!(plan.files.iter().all(|f| f.change == Change::Added));

    let reviewer = plan.files.iter().find(|f| f.id == "reviewer").unwrap();
    let c = reviewer.collision.as_ref().unwrap();
    assert_eq!(c.owner, SourceKind::Worker);
    assert_eq!(c.worker.as_deref(), Some("kanban"));
    assert_eq!(c.version.as_deref(), Some("1.6.1"));
    assert_eq!(reviewer.local, LocalState::Occupied);
    assert_eq!(reviewer.default, Some(Decision::Overwrite));
    assert_eq!(reviewer.options, vec![Decision::Overwrite, Decision::Keep]);
    assert_eq!(plan.warnings.len(), 1);
    assert_eq!(plan.warnings[0].code, "agent_overwrite");
    assert!(plan.warnings[0].message.contains("worker kanban 1.6.1"));

    let flow = plan
        .files
        .iter()
        .find(|f| f.path.ends_with("flow.md"))
        .unwrap();
    assert_eq!(flow.id, "acme/team/tickets/flow");
    assert_eq!(flow.local, LocalState::Absent);
    assert!(flow.collision.is_none());

    // kanban 1.5.2 is outside ^1.4? No: 1.5.2 satisfies ^1.4 → nothing to do.
    assert_eq!(plan.workers.len(), 1);
    assert_eq!(plan.workers[0].action, WorkerAction::None);
    assert_eq!(plan.workers[0].installed.as_deref(), Some("1.5.2"));
    assert!(plan.blocking.is_empty());
    assert_eq!(plan.functions.len(), 1);
    assert_eq!(plan.capabilities.functions_added.len(), 1);
    assert_eq!(plan.counts.agents, 2);
    assert_eq!(plan.counts.skills, 2);
    assert_eq!(plan.counts.collisions, 1);

    // The plan was stored with the bodies it refers to.
    let record = store::load(&p.env.plans_dir, &plan.plan_id)
        .unwrap()
        .unwrap();
    assert!(
        record
            .contents
            .blobs
            .contains_key(&sha256_hex(PLANNER_V1.as_bytes()))
    );
    assert!(record.contents.ours.contains_key("agents/reviewer.md"));
}

#[tokio::test]
async fn install_plan_warns_local_global_and_builtin_collisions() {
    let p = project();
    p.registry.publish(
        "1.0.0",
        &[
            ("agents/mine.md", "---\nname: Mine (kit)\n---\nx\n"),
            ("agents/glob.md", "---\nname: Glob\n---\nx\n"),
            ("agents/default.md", "---\nname: Default (kit)\n---\nx\n"),
            ("agents/same.md", "---\nname: Same\n---\nx\n"),
        ],
        &[],
    );
    write(
        &p.env.agents_folder.join("mine.md"),
        "---\nname: Mine\n---\nhand-made\n",
    );
    write(
        &p.root.join("home-agents/glob.md"),
        "---\nname: Glob\n---\nglobal\n",
    );
    write(
        &p.env.agents_folder.join("same.md"),
        "---\nname: Same\n---\nx\n",
    );

    let plan = plan_download(&p, KIT).await.plan.unwrap();
    let by_id = |id: &str| plan.files.iter().find(|f| f.id == id).unwrap();
    assert_eq!(
        by_id("mine").collision.as_ref().unwrap().owner,
        SourceKind::Local
    );
    assert_eq!(
        by_id("glob").collision.as_ref().unwrap().owner,
        SourceKind::Global
    );
    assert_eq!(
        by_id("default").collision.as_ref().unwrap().owner,
        SourceKind::Builtin
    );
    // Identical content is no collision at all.
    assert!(by_id("same").collision.is_none());
    assert_eq!(by_id("same").local, LocalState::Intact);
    let codes: Vec<&str> = plan.warnings.iter().map(|w| w.code.as_str()).collect();
    assert_eq!(
        codes,
        vec![
            "builtin_override",
            "agent_shadows_global",
            "agent_overwrite_local"
        ]
    );
    assert!(plan.workers.is_empty());
}

const MINE: &str = "---\nname: Mine\n---\nwritten here\n";

fn choice(path: &str, d: Decision) -> BTreeMap<String, DecisionInput> {
    BTreeMap::from([(path.to_string(), DecisionInput::Choice(d))])
}

/// What a person wrote is never replaced without them saying so: a profile or
/// skill file of their own, a worker's or another kit's profile they edited.
#[tokio::test]
async fn replacing_what_a_person_wrote_needs_an_answer() {
    let p = project();
    p.registry.publish(
        "1.0.0",
        &[
            ("agents/mine.md", REVIEWER),
            ("agents/planner.md", PLANNER_V1),
            ("agents/reviewer.md", REVIEWER),
            ("skills/tickets/flow.md", FLOW_V1),
            // Nothing of theirs is lost here: `glob` and `default` are only
            // shadowed, and nobody edited `shipped`.
            ("agents/default.md", REVIEWER),
            ("agents/glob.md", REVIEWER),
            ("agents/shipped.md", REVIEWER),
        ],
        &[("kanban", "^1.4", "1.6.1")],
    );
    let agent = |id: &str| p.env.agents_folder.join(format!("{id}.md"));
    write(&agent("mine"), MINE);
    write(
        &p.env.skills_folder.join("acme/team/tickets/flow.md"),
        "my flow\n",
    );
    kanban_shipped_reviewer(&p, "---\nname: Reviewer\n---\nReview the kanban way.\n");
    write(&agent("reviewer"), MINE);
    write(&p.root.join("home-agents/glob.md"), MINE);
    write(&agent("planner"), MINE);
    write(&agent("shipped"), PLANNER_V2);
    let record = |text: &str| super::lock::LockedFile {
        sha256: sha256_hex(text.as_bytes()),
        skipped: false,
    };
    let mut lock = KitsLock::default();
    lock.kits.insert(
        "other/kit".into(),
        super::lock::LockedKit {
            requested: "latest".into(),
            version: "2.0.0".into(),
            installed_at: String::new(),
            workers: BTreeMap::new(),
            files: BTreeMap::from([
                ("agents/planner.md".into(), record(PLANNER_V1)),
                ("agents/shipped.md".into(), record(PLANNER_V2)),
            ]),
            ignored_versions: vec![],
        },
    );
    lock.write(&p.env.lock_path).unwrap();

    let out = download(&p, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Planned, "never by itself");
    assert!(
        out.message.contains(
            "4 decision(s) required: agents/mine.md (overwrite | keep), agents/planner.md (overwrite"
        ),
        "{}",
        out.message
    );
    let plan = out.plan.unwrap();
    let theirs = [
        ("agents/mine.md", "replacing it loses that profile"),
        (
            "agents/planner.md",
            "belongs to kit other/kit 2.0.0 and was edited in this project",
        ),
        (
            "agents/reviewer.md",
            "was edited in this project; replacing it loses those edits",
        ),
        (
            "skills/acme/team/tickets/flow.md",
            "already exists in this project",
        ),
    ];
    for f in &plan.files {
        assert_eq!(
            f.options,
            vec![Decision::Overwrite, Decision::Keep],
            "{}",
            f.path
        );
        let own = theirs.iter().any(|(path, _)| *path == f.path);
        assert_eq!(
            f.default,
            (!own).then_some(Decision::Overwrite),
            "{}",
            f.path
        );
    }
    assert_eq!(plan.counts.decisions_required, theirs.len());
    for (path, words) in theirs {
        let w = plan
            .warnings
            .iter()
            .find(|w| w.path.as_deref() == Some(path));
        assert!(w.unwrap().message.contains(words), "{w:?}");
    }

    // No answer, or one short of all: refused by name, and nothing is done.
    let before = std::fs::read(&p.env.lock_path).unwrap();
    let mut answers = BTreeMap::new();
    for (path, _) in theirs {
        let e = apply(&p, &plan.plan_id, answers.clone()).await.unwrap_err();
        assert!(e.starts_with("D513 invalid_input: "), "{e}");
        assert!(
            e.contains(&format!("{path} needs a decision (overwrite | keep)")),
            "{e}"
        );
        answers.extend(choice(path, Decision::Keep));
    }
    assert!(p.log.lock().unwrap().is_empty(), "no download, no worker");
    assert_eq!(std::fs::read(&p.env.lock_path).unwrap(), before);
    assert!(!agent("default").exists());

    // The same plan takes the answers.
    answers.extend(choice("agents/reviewer.md", Decision::Overwrite));
    apply(&p, &plan.plan_id, answers).await.unwrap();
    assert_eq!(read(&agent("mine")), MINE);
    assert_eq!(read(&agent("planner")), MINE);
    assert_eq!(read(&agent("reviewer")), REVIEWER);
    assert_eq!(read(&agent("shipped")), REVIEWER);
    assert_eq!(read(&p.root.join("home-agents/glob.md")), MINE);
    assert_eq!(
        read(&p.env.skills_folder.join("acme/team/tickets/flow.md")),
        "my flow\n"
    );
    let kit = &lock_of(&p).kits[KIT];
    assert!(kit.files["agents/mine.md"].skipped && !kit.files["agents/reviewer.md"].skipped);
}

/// A plan an earlier version saved, whose default was to replace the person's
/// profile, asks too once this version reads it.
#[tokio::test]
async fn a_plan_saved_by_an_earlier_version_asks_too() {
    let p = project();
    publish_v1(&p);
    compose_declares(&p, "^1.4", "1.6.1");
    let mine = p.env.agents_folder.join("planner.md");
    write(&mine, MINE);
    let plan = plan_download(&p, KIT).await.plan.unwrap();
    let mut record = store::load(&p.env.plans_dir, &plan.plan_id)
        .unwrap()
        .unwrap();
    let saved = |f: &&mut super::plan::PlanFile| f.path == "agents/planner.md";
    record.plan.files.iter_mut().find(saved).unwrap().default = Some(Decision::Overwrite);
    record.plan.counts.decisions_required = 0;
    // Its apply replaced the profile and died; the person put theirs back.
    let mut progress = super::store::ApplyProgress::default();
    progress.written.insert(
        "agents/planner.md".into(),
        sha256_hex(PLANNER_V1.as_bytes()),
    );
    record.progress = Some(progress);
    store::save(&p.env.plans_dir, &record).unwrap();

    let listed = store::for_kit(&p.env.plans_dir, KIT, chrono::Utc::now());
    assert_eq!(file_of(&listed[0].plan, "agents/planner.md").default, None);
    assert_eq!(listed[0].plan.counts.decisions_required, 1);
    let e = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap_err();
    assert!(e.contains("agents/planner.md needs a decision"), "{e}");
    assert_eq!(read(&mine), MINE);
    let keep = choice("agents/planner.md", Decision::Keep);
    apply(&p, &plan.plan_id, keep).await.unwrap();
    assert_eq!(read(&mine), MINE);
}

/// An update that adds a file asks the same.
#[tokio::test]
async fn an_update_asks_before_it_replaces_a_persons_file() {
    let p = project();
    installed_v1(&p).await;
    p.registry.publish(
        "1.1.0",
        &[
            ("agents/planner.md", PLANNER_V2),
            ("agents/reviewer.md", REVIEWER),
            ("agents/researcher.md", REVIEWER),
        ],
        &[],
    );
    let mine = p.env.agents_folder.join("researcher.md");
    write(&mine, MINE);
    let plan = plan_download(&p, KIT).await.plan.unwrap();
    let f = file_of(&plan, "agents/researcher.md");
    assert_eq!((f.change, f.default), (Change::Added, None));
    let e = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap_err();
    assert!(e.contains("agents/researcher.md needs a decision"), "{e}");
    assert_eq!(read(&mine), MINE);
    assert_eq!(read(&p.env.agents_folder.join("planner.md")), PLANNER_V1);
    let keep = choice("agents/researcher.md", Decision::Keep);
    apply(&p, &plan.plan_id, keep).await.unwrap();
    assert_eq!(read(&mine), MINE);
    assert_eq!(read(&p.env.agents_folder.join("planner.md")), PLANNER_V2);
}

/// A merged profile or skill the next scan would leave out is not written.
#[tokio::test]
async fn a_merged_text_that_would_not_load_is_refused() {
    let p = project();
    installed_v1(&p).await;
    publish_v2(&p);
    let planner = p.env.agents_folder.join("planner.md");
    let mine = PLANNER_V1.replace("sonnet", "haiku");
    write(&planner, &mine);
    let flow = p.env.skills_folder.join("acme/team/tickets/flow.md");
    write(&flow, &FLOW_V1.replace("Step two.", "Step two (mine)."));
    let plan = plan_download(&p, KIT).await.plan.unwrap();
    let flow_path = "skills/acme/team/tickets/flow.md";
    let merged = |agent: &str, skill: &str| {
        let text = |content: &str| DecisionInput::Detailed {
            choice: Decision::Merged,
            content: Some(content.into()),
        };
        BTreeMap::from([
            ("agents/planner.md".to_string(), text(agent)),
            (flow_path.to_string(), text(skill)),
        ])
    };
    let good = "---\nname: Planner\nmodel: haiku\n---\nPlan features.\nOpen PRs.\n";
    for (agent, skill, path, why) in [
        (
            "---\nmodel: haiku\n---\nPlan.\n",
            FLOW_V2,
            "agents/planner.md",
            "non-empty `name`",
        ),
        (
            "Plan features.\n",
            FLOW_V2,
            "agents/planner.md",
            "missing YAML frontmatter",
        ),
        (
            "---\nname: Planner\nicon: rocket-ship\n---\nPlan.\n",
            FLOW_V2,
            "agents/planner.md",
            "`icon`",
        ),
        (good, "---\nname: flow\n---\n", flow_path, "empty body"),
    ] {
        let e = apply(&p, &plan.plan_id, merged(agent, skill))
            .await
            .unwrap_err();
        assert!(e.starts_with("D513 invalid_input: "), "{e}");
        assert!(e.contains(path) && e.contains(why), "{e}");
        assert_eq!(read(&planner), mine);
    }
    assert!(p.log.lock().unwrap().is_empty());
    apply(&p, &plan.plan_id, merged(good, FLOW_V2))
        .await
        .unwrap();
    assert_eq!(read(&planner), good);
    assert_eq!(read(&flow), FLOW_V2);
}

/// Nor is the worker's own merge, when both sides wrote the same field in
/// different places and the profile would be gone.
#[tokio::test]
async fn a_clean_merge_that_would_not_load_is_refused() {
    let p = project();
    let v = |head: &str, tail: &str| {
        format!(
            "---\nname: Planner\n{head}color: blue\nicon: search\nmodel: sonnet\n{tail}---\nPlan.\n"
        )
    };
    p.registry
        .publish("1.0.0", &[("agents/planner.md", &v("", ""))], &[]);
    let plan = plan_download(&p, "acme/team@^1").await.plan.unwrap();
    apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    p.registry.publish(
        "1.1.0",
        &[("agents/planner.md", &v("hidden: true\n", ""))],
        &[],
    );
    let planner = p.env.agents_folder.join("planner.md");
    let mine = v("", "hidden: false\n");
    write(&planner, &mine);
    let plan = plan_download(&p, KIT).await.plan.unwrap();
    let f = file_of(&plan, "agents/planner.md");
    assert_eq!(f.default, Some(Decision::Merged));
    let e = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap_err();
    assert!(
        e.starts_with("D513 invalid_input: agents/planner.md"),
        "{e}"
    );
    assert!(e.contains("duplicate"), "{e}");
    assert_eq!(read(&planner), mine);
    apply(
        &p,
        &plan.plan_id,
        choice("agents/planner.md", Decision::Mine),
    )
    .await
    .unwrap();
    assert_eq!(read(&planner), mine);
}

#[tokio::test]
async fn install_plan_blocks_without_compose_and_when_deprecated() {
    let mut p = project();
    publish_v1(&p);
    p.compose.available = false;
    let plan = plan_download(&p, KIT).await.plan.unwrap();
    // kanban is not declared: adding it needs Compose.
    assert_eq!(plan.workers[0].action, WorkerAction::Add);
    assert_eq!(plan.blocking[0].code, "compose_not_running");
    assert!(!super::plan::auto_applicable(&plan));
    let err = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap_err();
    assert!(err.starts_with("D514"), "{err}");

    p.compose.available = true;
    p.registry.deprecate("1.0.0");
    let plan = plan_download(&p, KIT).await.plan.unwrap();
    assert_eq!(plan.blocking.len(), 1);
    assert_eq!(plan.blocking[0].code, "kit_deprecated");
    assert!(plan.blocking[0].message.contains("acme/team2"));
}

#[tokio::test]
async fn a_kit_installs_without_a_worker_this_computer_has_no_build_of() {
    let mut p = project();
    p.registry.targets = vec!["wasm32-unknown-unknown".into()];
    publish_v1(&p);
    let plan = plan_download(&p, KIT).await.plan.unwrap();
    assert_eq!(plan.workers[0].action, WorkerAction::None);
    assert!(plan.blocking.is_empty());
    let said = plan.warnings.iter().find(|w| w.code == "worker_no_build");
    let said = &said.expect("the person is told").message;
    assert!(
        said.contains("kanban") && said.contains(env!("TARGET")) && !said.contains("  "),
        "{said}"
    );

    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied);
    assert!(out.report.unwrap().workers_added.is_empty());
    let log = p.log.lock().unwrap().clone();
    assert!(
        !log.iter().any(|l| l.starts_with("compose::add")),
        "{log:?}"
    );
    assert_eq!(read(&p.env.agents_folder.join("planner.md")), PLANNER_V1);
    // A later version of the worker that has one is offered as any other is.
    let lock = KitsLock::read(&p.env.lock_path).unwrap();
    assert_eq!(lock.kits[KIT].workers["kanban"], "^1.4");

    // An update speaks of the worker that is new in it, and not again of the one the person was told of.
    publish_v2(&p);
    let plan = plan_download(&p, KIT).await.plan.unwrap();
    assert_eq!(plan.kind, PlanKind::Update);
    let said: Vec<_> = plan.warnings.iter().map(|w| w.message.as_str()).collect();
    assert!(
        said.len() == 1 && said[0].starts_with("github "),
        "{said:?}"
    );
}

#[tokio::test]
async fn a_worker_the_project_has_is_missing_nothing_for_want_of_a_build() {
    let mut p = project();
    p.registry.targets = vec!["wasm32-unknown-unknown".into()];
    publish_v1(&p);
    let mut detail = p.registry.build_detail("1.0.0").unwrap();
    detail.workers[0].no_build_for = Some("this-computer".into());
    compose_declares(&p, "1.5.2", "1.5.2");
    let lock = KitsLock::default();
    for (installed, path, left) in [
        (Some("1.5.2"), false, None),
        (None, false, None),
        (Some("0.9.0"), true, None),
        (Some("0.9.0"), false, Some("it stays on 0.9.0")),
    ] {
        let mut view = super::plan::LocalView::load(&p.env, &lock, true);
        let kanban = view.declared.get_mut("kanban").unwrap();
        kanban.resolved = installed.map(String::from);
        kanban.path = path;
        let now = chrono::Utc::now();
        let (plan, _) = super::plan::build_install_plan(&view, &p.registry, &detail, "latest", now)
            .await
            .unwrap();
        assert_eq!(plan.workers[0].action, WorkerAction::None);
        let said = plan.warnings.iter().find(|w| w.code == "worker_no_build");
        assert_eq!(said.is_some(), left.is_some(), "{installed:?} {path}");
        if let (Some(said), Some(left)) = (said, left) {
            assert!(said.message.contains(left), "{}", said.message);
        }
    }
}

#[tokio::test]
async fn a_worker_with_a_build_for_this_computer_is_added() {
    let mut p = project();
    p.registry.targets = vec!["wasm32-unknown-unknown".into(), env!("TARGET").into()];
    publish_v1(&p);
    let plan = plan_download(&p, KIT).await.plan.unwrap();
    assert_eq!(plan.workers[0].action, WorkerAction::Add);
    assert!(plan.warnings.iter().all(|w| w.code != "worker_no_build"));
}

#[test]
fn a_build_for_the_same_system_runs_whatever_its_c_library() {
    use super::registry::runs_on;
    let of = |targets: &[&str]| targets.iter().map(|t| t.to_string()).collect::<Vec<_>>();
    let host = "x86_64-unknown-linux-gnu";
    assert!(runs_on(host, &of(&["x86_64-unknown-linux-musl"])));
    assert!(!runs_on(
        host,
        &of(&["aarch64-unknown-linux-gnu", "x86_64-apple-darwin"])
    ));
    assert!(!runs_on(
        "x86_64-pc-windows-msvc",
        &of(&[host, "aarch64-apple-darwin"])
    ));
}

#[tokio::test]
async fn apply_install_runs_workers_then_files_then_lock() {
    let p = project();
    publish_v1(&p);
    kanban_shipped_reviewer(&p, "---\nname: Reviewer\n---\nReview the kanban way.\n");
    let plan = plan_download(&p, KIT).await.plan.unwrap();
    assert_eq!(plan.workers[0].action, WorkerAction::Add);

    // Keep the worker's reviewer, take everything else.
    let decisions = BTreeMap::from([(
        "agents/reviewer.md".to_string(),
        DecisionInput::Choice(Decision::Keep),
    )]);
    let out = apply(&p, &plan.plan_id, decisions).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied);
    let report = out.report.unwrap();

    // Download (counted) → compose::add → files → lock.
    let log = p.log.lock().unwrap().clone();
    assert_eq!(log[0], "download 1.0.0 ci=false");
    assert_eq!(
        log[1],
        r#"compose::add [{"version":"^1.4","worker":"kanban"}]"#
    );
    assert_eq!(*p.compose.present_at_add.lock().unwrap(), vec![false]);
    assert_eq!(report.workers_added, vec!["kanban"]);
    assert_eq!(
        report.steps.iter().map(|s| s.state).collect::<Vec<_>>(),
        vec![super::store::StepState::Done; 3]
    );

    assert_eq!(read(&p.env.agents_folder.join("planner.md")), PLANNER_V1);
    assert_eq!(
        read(&p.env.agents_folder.join("reviewer.md")),
        "---\nname: Reviewer\n---\nReview the kanban way.\n"
    );
    assert_eq!(
        read(&p.env.skills_folder.join("acme/team/tickets/flow.md")),
        FLOW_V1
    );

    let lock = KitsLock::read(&p.env.lock_path).unwrap();
    let kit = &lock.kits[KIT];
    assert_eq!(kit.version, "1.0.0");
    assert_eq!(kit.requested, "latest");
    assert_eq!(kit.workers["kanban"], "^1.4");
    assert!(kit.files["agents/reviewer.md"].skipped);
    assert!(!kit.files["agents/planner.md"].skipped);
    assert_eq!(
        kit.files["skills/acme/team/tickets/flow.md"].sha256,
        sha256_hex(FLOW_V1.as_bytes())
    );
    // The plan is gone once applied; agents the kit now provides are listed.
    assert!(
        store::load(&p.env.plans_dir, &plan.plan_id)
            .unwrap()
            .is_none()
    );
    assert_eq!(report.agents, vec!["planner"]);
    assert!(
        report
            .files_kept
            .contains(&"agents/reviewer.md".to_string())
    );

    // A second download of the same version is a no-op.
    let again = plan_download(&p, KIT).await;
    assert_eq!(again.status, PlanStatus::UpToDate);
}

#[tokio::test]
async fn failed_compose_aborts_before_files_and_retry_converges() {
    let p = project();
    publish_v1(&p);
    let plan = plan_download(&p, KIT).await.plan.unwrap();
    *p.compose.fail_add.lock().unwrap() = true;
    let err = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap_err();
    assert!(err.starts_with("D515"), "{err}");
    assert!(!p.env.agents_folder.join("planner.md").exists());
    assert!(!p.env.lock_path.exists());
    // The journal recorded the failed step for the UI.
    let record = store::load(&p.env.plans_dir, &plan.plan_id)
        .unwrap()
        .unwrap();
    let progress = record.progress.unwrap();
    assert_eq!(progress.steps[0].state, super::store::StepState::Failed);

    *p.compose.fail_add.lock().unwrap() = false;
    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied);
    assert!(p.env.lock_path.exists());
}

#[tokio::test]
async fn journaled_writes_do_not_make_a_retried_plan_stale() {
    let p = project();
    publish_v1(&p);
    compose_declares(&p, "^1.4", "1.6.1");
    let plan = plan_download(&p, KIT).await.plan.unwrap();
    // Simulate an attempt that wrote planner.md and then died.
    let mut record = store::load(&p.env.plans_dir, &plan.plan_id)
        .unwrap()
        .unwrap();
    write(&p.env.agents_folder.join("planner.md"), PLANNER_V1);
    let mut progress = super::store::ApplyProgress::default();
    progress.written.insert(
        "agents/planner.md".into(),
        sha256_hex(PLANNER_V1.as_bytes()),
    );
    record.progress = Some(progress);
    store::save(&p.env.plans_dir, &record).unwrap();

    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied);
}

#[tokio::test]
async fn a_local_change_after_planning_replans_instead_of_applying() {
    let p = project();
    publish_v1(&p);
    compose_declares(&p, "^1.4", "1.6.1");
    let plan = plan_download(&p, KIT).await.plan.unwrap();
    write(
        &p.env.agents_folder.join("reviewer.md"),
        "---\nname: R\n---\nnew local file\n",
    );
    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Replanned);
    assert!(out.message.contains("agents/reviewer.md changed on disk"));
    let fresh = out.plan.unwrap();
    assert_ne!(fresh.plan_id, plan.plan_id);
    let reviewer = fresh.files.iter().find(|f| f.id == "reviewer").unwrap();
    assert_eq!(
        reviewer.collision.as_ref().unwrap().owner,
        SourceKind::Local
    );
    assert!(!p.env.lock_path.exists());
}

#[tokio::test]
async fn apply_true_installs_only_a_plan_without_warnings() {
    let p = project();
    publish_v1(&p);
    compose_declares(&p, "^1.4", "1.6.1");
    let out = service::download_kit(
        &p.env,
        &p.registry,
        &p.compose,
        "acme/team@1.0.0",
        true,
        timing(),
        &noop,
    )
    .await
    .unwrap();
    assert_eq!(out.status, PlanStatus::Applied);
    // An exact request installs that version and records its caret range.
    assert_eq!(
        KitsLock::read(&p.env.lock_path).unwrap().kits[KIT].requested,
        "^1.0.0"
    );

    // A collision keeps the plan for review even with apply=true.
    let q = project();
    publish_v1(&q);
    compose_declares(&q, "^1.4", "1.6.1");
    kanban_shipped_reviewer(&q, "---\nname: Reviewer\n---\nworker\n");
    let out = service::download_kit(&q.env, &q.registry, &q.compose, KIT, true, timing(), &noop)
        .await
        .unwrap();
    assert_eq!(out.status, PlanStatus::Planned);
    assert!(out.message.starts_with("Not applied automatically"));
}

#[tokio::test]
async fn unknown_kits_and_versions_are_d510() {
    let p = project();
    publish_v1(&p);
    let err = service::download_kit(
        &p.env,
        &p.registry,
        &p.compose,
        "acme/nope",
        false,
        timing(),
        &noop,
    )
    .await
    .unwrap_err();
    assert!(err.starts_with("D510"), "{err}");
    let err = service::download_kit(
        &p.env,
        &p.registry,
        &p.compose,
        "acme/team@9.0.0",
        false,
        timing(),
        &noop,
    )
    .await
    .unwrap_err();
    assert!(err.contains("no version or tag"), "{err}");
    let err = service::download_kit(
        &p.env,
        &p.registry,
        &p.compose,
        "acme/team@^3",
        false,
        timing(),
        &noop,
    )
    .await
    .unwrap_err();
    assert!(err.contains("satisfies"), "{err}");
    let err = service::download_kit(
        &p.env,
        &p.registry,
        &p.compose,
        "Acme",
        false,
        timing(),
        &noop,
    )
    .await
    .unwrap_err();
    assert!(err.starts_with("D511"), "{err}");
}

// ───────────────────────── update ────────────────────────────────────

async fn installed_v1(p: &Project) {
    publish_v1(p);
    compose_declares(p, "^1.4", "1.6.1");
    let plan = plan_download(p, "acme/team@^1").await.plan.unwrap();
    apply(p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    p.log.lock().unwrap().clear();
}

#[tokio::test]
async fn update_plan_merges_edits_and_flags_conflicts() {
    let p = project();
    installed_v1(&p).await;
    publish_v2(&p);
    // Edit flow.md where the kit also changed it (conflict), and legacy/old.md
    // which the kit removes (kept as local).
    let flow = p.env.skills_folder.join("acme/team/tickets/flow.md");
    write(
        &flow,
        "# Flow\n\nStep one.\nStep two (mine).\nStep three.\n",
    );
    let old = p.env.skills_folder.join("acme/team/legacy/old.md");
    write(&old, "# Legacy\n\nmy notes\n");

    let out = plan_download(&p, KIT).await;
    let plan = out.plan.unwrap();
    assert_eq!(plan.kind, PlanKind::Update);
    assert_eq!(plan.from.as_deref(), Some("1.0.0"));
    assert_eq!(plan.to.as_deref(), Some("1.1.0"));
    assert_eq!(plan.bump.as_deref(), Some("minor"));
    assert!(!plan.major);
    // `requested` is carried from the lock.
    assert_eq!(plan.requested, "^1");
    assert_eq!(plan.notes.as_deref(), Some("notes for 1.1.0"));

    let by_path = |p_: &str| plan.files.iter().find(|f| f.path == p_).unwrap();
    let planner = by_path("agents/planner.md");
    assert_eq!(planner.change, Change::Modified);
    assert_eq!(planner.local, LocalState::Intact);
    assert_eq!(planner.default, Some(Decision::Kit));
    let changes = planner.agent_changes.as_ref().unwrap();
    assert_eq!(
        changes.fields.get("model"),
        Some(&(Some("sonnet".to_string()), Some("opus".to_string())))
    );
    assert_eq!(changes.functions_added, vec!["github::pr::create"]);
    assert_eq!(planner.body_changed, Some(true));

    let flow_f = by_path("skills/acme/team/tickets/flow.md");
    assert_eq!(flow_f.local, LocalState::Edited);
    assert_eq!(flow_f.merge, Some(super::merge::MergeStatus::Conflicts));
    assert_eq!(flow_f.default, None);
    assert_eq!(
        flow_f.options,
        vec![Decision::Kit, Decision::Mine, Decision::Merged]
    );

    let triage = by_path("skills/acme/team/tickets/triage.md");
    assert_eq!(triage.change, Change::Added);

    let legacy = by_path("skills/acme/team/legacy/old.md");
    assert_eq!(legacy.change, Change::Removed);
    assert_eq!(legacy.default, Some(Decision::Keep));

    // reviewer.md did not change: not in the plan.
    assert!(plan.files.iter().all(|f| f.id != "reviewer"));
    assert_eq!(plan.counts.unchanged, 1);
    assert_eq!(plan.counts.conflicts, 1);
    assert_eq!(plan.counts.decisions_required, 1);

    // kanban ^1.4 → ^1.6: 1.6.1 already satisfies, the declaration moves.
    let kanban = plan.workers.iter().find(|w| w.name == "kanban").unwrap();
    assert_eq!(kanban.action, WorkerAction::Redeclare);
    assert_eq!(kanban.range_from.as_deref(), Some("^1.4"));
    let github = plan.workers.iter().find(|w| w.name == "github").unwrap();
    assert_eq!(github.action, WorkerAction::Add);
    assert_eq!(plan.capabilities.workers_added, vec!["github"]);
    assert_eq!(
        plan.capabilities.models_changed[0].to.as_deref(),
        Some("opus")
    );

    // Without a decision for the conflict the apply refuses.
    let err = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap_err();
    assert!(err.starts_with("D513"), "{err}");
    assert!(err.contains("needs a decision"), "{err}");
    // Markers left in the resolved text are refused too.
    let record = store::load(&p.env.plans_dir, &plan.plan_id)
        .unwrap()
        .unwrap();
    let with_markers = record.contents.merged[&flow_f.path].clone();
    let err = apply(
        &p,
        &plan.plan_id,
        BTreeMap::from([(
            flow_f.path.clone(),
            DecisionInput::Detailed {
                choice: Decision::Merged,
                content: Some(with_markers),
            },
        )]),
    )
    .await
    .unwrap_err();
    assert!(err.contains("conflict markers"), "{err}");

    let resolved = "# Flow\n\nStep one.\nStep two (mine + kit).\nStep three.\n";
    let out = apply(
        &p,
        &plan.plan_id,
        BTreeMap::from([(
            flow_f.path.clone(),
            DecisionInput::Detailed {
                choice: Decision::Merged,
                content: Some(resolved.into()),
            },
        )]),
    )
    .await
    .unwrap();
    assert_eq!(out.status, PlanStatus::Applied);
    let report = out.report.unwrap();
    assert_eq!(report.files_merged, vec![flow_f.path.clone()]);
    assert_eq!(read(&flow), resolved);
    assert_eq!(read(&p.env.agents_folder.join("planner.md")), PLANNER_V2);
    assert_eq!(read(&old), "# Legacy\n\nmy notes\n");
    assert!(
        p.env
            .skills_folder
            .join("acme/team/tickets/triage.md")
            .exists()
    );

    // Rejected applies counted nothing; one compose::add for the new worker
    // and the moved declaration.
    let log = p.log.lock().unwrap().clone();
    assert_eq!(log.len(), 2, "{log:?}");
    assert_eq!(log[0], "download 1.1.0 ci=false");
    assert!(
        log[1].contains(r#""worker":"kanban""#) && log[1].contains(r#""worker":"github""#),
        "{log:?}"
    );

    let lock = KitsLock::read(&p.env.lock_path).unwrap();
    let kit = &lock.kits[KIT];
    assert_eq!(kit.version, "1.1.0");
    assert_eq!(kit.workers["kanban"], "^1.6");
    // The merge base moves to the kit's new version; the file reads as edited.
    assert_eq!(
        kit.files[&flow_f.path].sha256,
        sha256_hex(FLOW_V2.as_bytes())
    );
    assert!(!kit.files.contains_key("skills/acme/team/legacy/old.md"));
    let listing = service::list(&p.env).unwrap();
    assert_eq!(listing.kits[0].files.edited, 1);
}

#[tokio::test]
async fn clean_merges_are_the_default_and_removed_intact_files_go() {
    let p = project();
    installed_v1(&p).await;
    publish_v2(&p);
    let flow = p.env.skills_folder.join("acme/team/tickets/flow.md");
    // Edit a different line than the kit did.
    write(
        &flow,
        "# Flow (mine)\n\nStep one.\nStep two.\nStep three.\n",
    );
    let plan = plan_download(&p, KIT).await.plan.unwrap();
    let f = plan
        .files
        .iter()
        .find(|f| f.path.ends_with("flow.md"))
        .unwrap();
    assert_eq!(f.merge, Some(super::merge::MergeStatus::Clean));
    assert_eq!(f.default, Some(Decision::Merged));
    assert!(plan.warnings.iter().any(|w| w.code == "local_edits_merged"));
    let legacy = plan
        .files
        .iter()
        .find(|f| f.path.ends_with("old.md"))
        .unwrap();
    assert_eq!(legacy.default, Some(Decision::Remove));

    apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(
        read(&flow),
        "# Flow (mine)\n\nStep one.\nStep two (kit).\nStep three.\n"
    );
    assert!(!p.env.skills_folder.join("acme/team/legacy/old.md").exists());
    // The emptied directory went with it.
    assert!(!p.env.skills_folder.join("acme/team/legacy").exists());
}

#[tokio::test]
async fn skipped_files_stay_skipped_across_updates() {
    let p = project();
    publish_v1(&p);
    compose_declares(&p, "^1.4", "1.6.1");
    kanban_shipped_reviewer(&p, "---\nname: Reviewer\n---\nworker\n");
    let plan = plan_download(&p, KIT).await.plan.unwrap();
    apply(
        &p,
        &plan.plan_id,
        BTreeMap::from([(
            "agents/reviewer.md".into(),
            DecisionInput::Choice(Decision::Keep),
        )]),
    )
    .await
    .unwrap();
    // 1.1.0 changes the reviewer.
    p.registry.publish(
        "1.1.0",
        &[
            ("agents/planner.md", PLANNER_V1),
            (
                "agents/reviewer.md",
                "---\nname: Reviewer\n---\nReview v2.\n",
            ),
            ("skills/tickets/flow.md", FLOW_V1),
            ("skills/legacy/old.md", LEGACY),
        ],
        &[("kanban", "^1.4", "1.6.1")],
    );
    let plan = plan_download(&p, KIT).await.plan.unwrap();
    let reviewer = plan.files.iter().find(|f| f.id == "reviewer").unwrap();
    assert_eq!(reviewer.change, Change::Kept);
    assert!(reviewer.skipped);
    assert_eq!(reviewer.default, Some(Decision::Keep));
    apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(
        read(&p.env.agents_folder.join("reviewer.md")),
        "---\nname: Reviewer\n---\nworker\n"
    );
    assert!(
        KitsLock::read(&p.env.lock_path).unwrap().kits[KIT].files["agents/reviewer.md"].skipped
    );
}

#[tokio::test]
async fn taking_a_profile_from_another_kit_marks_it_skipped_there() {
    let p = project();
    installed_v1(&p).await;
    // Pretend a second kit is being installed that ships planner too: reuse
    // the registry by renaming the lock entry of the first kit.
    let mut lock = KitsLock::read(&p.env.lock_path).unwrap();
    let entry = lock.kits.remove(KIT).unwrap();
    lock.kits.insert("other/kit".into(), entry);
    lock.write(&p.env.lock_path).unwrap();
    write(
        &p.env.agents_folder.join("planner.md"),
        "---\nname: Planner (other)\n---\nx\n",
    );
    let mut lock = KitsLock::read(&p.env.lock_path).unwrap();
    lock.kits.get_mut("other/kit").unwrap().files.insert(
        "agents/planner.md".into(),
        super::lock::LockedFile {
            sha256: sha256_hex(b"---\nname: Planner (other)\n---\nx\n"),
            skipped: false,
        },
    );
    lock.write(&p.env.lock_path).unwrap();

    let plan = plan_download(&p, KIT).await.plan.unwrap();
    let planner = plan.files.iter().find(|f| f.id == "planner").unwrap();
    let c = planner.collision.as_ref().unwrap();
    assert_eq!(c.owner, SourceKind::Kit);
    assert_eq!(c.kit.as_deref(), Some("other/kit"));
    assert!(
        plan.warnings
            .iter()
            .any(|w| w.code == "agent_overwrite_kit")
    );
    apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    let lock = KitsLock::read(&p.env.lock_path).unwrap();
    assert!(lock.kits["other/kit"].files["agents/planner.md"].skipped);
    assert!(!lock.kits[KIT].files["agents/planner.md"].skipped);
}

#[tokio::test]
async fn major_jumps_are_flagged_and_out_of_range_workers_update() {
    let p = project();
    installed_v1(&p).await;
    p.registry.publish(
        "2.0.0",
        &[("agents/planner.md", PLANNER_V2)],
        &[("kanban", "^2.0", "2.1.0")],
    );
    let out = service::plan_update(&p.env, &p.registry, &p.compose, KIT, Some("2.0.0"))
        .await
        .unwrap();
    let plan = out.plan.unwrap();
    assert!(plan.major);
    assert_eq!(plan.warnings[0].code, "major_update");
    let kanban = &plan.workers[0];
    assert_eq!(kanban.action, WorkerAction::Update);
    assert_eq!(kanban.to.as_deref(), Some("2.1.0"));
    // Same-version plan-update is "up to date".
    let out = service::plan_update(&p.env, &p.registry, &p.compose, KIT, Some("1.0.0"))
        .await
        .unwrap();
    assert_eq!(out.status, PlanStatus::UpToDate);
}

// ───────────────────────── removal ───────────────────────────────────

#[tokio::test]
async fn removal_deletes_intact_files_keeps_edited_and_drops_the_lock() {
    let p = project();
    installed_v1(&p).await;
    let flow = p.env.skills_folder.join("acme/team/tickets/flow.md");
    write(&flow, "# Flow\n\nmine\n");
    let out = service::plan_remove(&p.env, &p.compose, KIT).await.unwrap();
    let plan = out.plan.unwrap();
    assert_eq!(plan.kind, PlanKind::Remove);
    let flow_f = plan
        .files
        .iter()
        .find(|f| f.path.ends_with("flow.md"))
        .unwrap();
    assert_eq!(flow_f.default, Some(Decision::Keep));
    assert_eq!(plan.warnings[0].code, "edited_file_kept");
    let kanban = &plan.workers[0];
    assert_eq!(kanban.action, WorkerAction::Remove);

    // Untick nothing: workers stay.
    let out = service::run_apply(
        &p.env,
        &p.registry,
        &p.compose,
        &plan.plan_id,
        &BTreeMap::new(),
        &["kanban".to_string()],
        timing(),
        &noop,
    )
    .await
    .unwrap();
    let report = out.report.unwrap();
    assert_eq!(report.workers_removed, vec!["kanban"]);
    assert!(
        p.log
            .lock()
            .unwrap()
            .contains(&"compose::remove kanban".to_string())
    );
    assert!(!p.env.agents_folder.join("planner.md").exists());
    assert_eq!(read(&flow), "# Flow\n\nmine\n");
    // Last kit removed: the lock file goes away.
    assert!(!p.env.lock_path.exists());
    assert!(!p.env.skills_folder.join("acme/team/legacy").exists());
}

const EDITED: &str = "---\nname: Reviewer\n---\nEdited while the workers installed.\n";

/// Version 1.2.0 leaves out the reviewer and `legacy`, and adds a worker.
fn publish_without_reviewer(p: &Project) {
    p.registry.publish(
        "1.2.0",
        &[
            ("agents/planner.md", PLANNER_V2),
            ("skills/tickets/flow.md", FLOW_V1),
        ],
        &[("kanban", "^1.4", "1.6.1"), ("github", "^2.0", "2.0.3")],
    );
}

/// What an apply that deletes `agents/reviewer.md` says when somebody edited
/// it after the plan was made.
fn assert_reviewer_kept(p: &Project, out: &super::service::KitPlanResponse, text: &str) {
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&p.env.agents_folder.join("reviewer.md")), text);
    let report = out.report.as_ref().unwrap();
    let path = "agents/reviewer.md".to_string();
    assert!(report.files_kept.contains(&path), "{report:?}");
    assert!(!report.files_removed.contains(&path), "{report:?}");
    let old = "skills/acme/team/legacy/old.md".to_string();
    assert!(report.files_removed.contains(&old), "{report:?}");
    assert!(!p.env.skills_folder.join("acme/team/legacy").exists());
    let warning = report
        .warnings
        .iter()
        .find(|w| w.code == "edited_file_kept")
        .unwrap_or_else(|| panic!("{:?}", report.warnings));
    assert_eq!(warning.path.as_ref(), Some(&path));
    assert!(out.message.contains(&warning.message), "{}", out.message);
    let lock = KitsLock::read(&p.env.lock_path).unwrap();
    let recorded = lock.kits.get(KIT).map(|k| k.files.contains_key(&path));
    assert_ne!(recorded, Some(true), "the kit no longer has it");
}

/// The workers' step can take minutes: a file edited meanwhile is not
/// deleted with what the plan saw.
#[tokio::test]
async fn an_update_keeps_a_dropped_file_edited_while_its_workers_install() {
    let p = project();
    installed_v1(&p).await;
    publish_without_reviewer(&p);
    let plan = plan_download(&p, KIT).await.plan.unwrap();
    let reviewer = p.env.agents_folder.join("reviewer.md");
    let file = plan.files.iter().find(|f| f.id == "reviewer").unwrap();
    assert_eq!(file.default, Some(Decision::Remove));
    *p.compose.on_add.lock().unwrap() =
        Some(Box::new(move || std::fs::write(&reviewer, EDITED).unwrap()));
    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_reviewer_kept(&p, &out, EDITED);
    // It is the project's own from now on: the next update asks nothing.
    let again = plan_download(&p, KIT).await;
    assert_eq!(again.status, PlanStatus::UpToDate, "{}", again.message);
}

#[tokio::test]
async fn a_removal_keeps_a_file_edited_while_its_workers_go() {
    let p = project();
    installed_v1(&p).await;
    let out = service::plan_remove(&p.env, &p.compose, KIT).await.unwrap();
    let plan = out.plan.unwrap();
    let reviewer = p.env.agents_folder.join("reviewer.md");
    let planner = p.env.agents_folder.join("planner.md");
    let gone = planner.clone();
    *p.compose.on_remove.lock().unwrap() = Some(Box::new(move || {
        std::fs::write(&reviewer, EDITED).unwrap();
        std::fs::remove_file(&gone).unwrap();
    }));
    let out = apply_removing_kanban(&p, &plan.plan_id, BTreeMap::new())
        .await
        .unwrap();
    assert_reviewer_kept(&p, &out, EDITED);
    // One somebody deleted meanwhile is what was asked for.
    let planner_path = "agents/planner.md".to_string();
    assert!(out.report.unwrap().files_removed.contains(&planner_path));
    assert!(!p.env.lock_path.exists());
}

/// An apply that stopped midway and is tried again deletes no more than the
/// first try would: a file kept is kept again, one that changed once more
/// makes a new plan, and one somebody wrote anew or put back as it was,
/// where the first try had deleted it, is kept.
#[cfg(unix)]
#[tokio::test]
async fn a_resumed_apply_deletes_only_what_the_plan_saw() {
    use std::os::unix::fs::PermissionsExt;
    for case in ["kept", "changed again", "written anew", "put back"] {
        let p = project();
        installed_v1(&p).await;
        let out = service::plan_remove(&p.env, &p.compose, KIT).await.unwrap();
        let plan = out.plan.unwrap();
        let reviewer = p.env.agents_folder.join("reviewer.md");
        let edit = |at: &Path| {
            let at = at.to_path_buf();
            Some(Box::new(move || std::fs::write(&at, EDITED).unwrap()) as Box<dyn FnOnce() + Send>)
        };
        let deleted = matches!(case, "written anew" | "put back");
        if !deleted {
            *p.compose.on_remove.lock().unwrap() = edit(&reviewer);
        }
        // legacy/old.md, after the agents, cannot be deleted at first.
        let legacy = p.env.skills_folder.join("acme/team/legacy");
        let allow = |mode| {
            std::fs::set_permissions(&legacy, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        allow(0o555);
        if writable_anyway(&legacy) {
            return;
        }
        let first = apply_removing_kanban(&p, &plan.plan_id, BTreeMap::new()).await;
        allow(0o755);
        let err = first.unwrap_err();
        assert!(err.contains("old.md"), "{err}");
        assert_eq!(reviewer.exists(), !deleted);

        if case == "changed again" {
            write(&reviewer, "---\nname: R\n---\nagain\n");
            let out = apply_removing_kanban(&p, &plan.plan_id, BTreeMap::new())
                .await
                .unwrap();
            assert_eq!(out.status, PlanStatus::Replanned, "{}", out.message);
            assert_eq!(read(&reviewer), "---\nname: R\n---\nagain\n");
            continue;
        }
        let mut text = EDITED;
        if case == "written anew" {
            *p.compose.on_remove.lock().unwrap() = edit(&reviewer);
        } else if case == "put back" {
            text = REVIEWER;
            write(&reviewer, text);
        }
        let out = apply_removing_kanban(&p, &plan.plan_id, BTreeMap::new())
            .await
            .unwrap();
        assert_reviewer_kept(&p, &out, text);
    }
}

/// A crash between a deletion and its line in the journal: the plan is no
/// longer what is on disk, so the next try makes a new one.
#[tokio::test]
async fn a_deletion_the_journal_missed_plans_again() {
    for update in [true, false] {
        let p = project();
        installed_v1(&p).await;
        publish_without_reviewer(&p);
        let plan = if update {
            plan_download(&p, KIT).await.plan
        } else {
            let out = service::plan_remove(&p.env, &p.compose, KIT).await;
            out.unwrap().plan
        };
        let reviewer = p.env.agents_folder.join("reviewer.md");
        std::fs::remove_file(&reviewer).unwrap();
        let out = apply(&p, &plan.unwrap().plan_id, BTreeMap::new()).await;
        let out = out.unwrap();
        assert_eq!(out.status, PlanStatus::Replanned, "{}", out.message);
        let fresh = out.plan.unwrap();
        let out = apply(&p, &fresh.plan_id, BTreeMap::new()).await.unwrap();
        assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
        assert!(!reviewer.exists());
        assert_eq!(p.env.agents_folder.join("planner.md").exists(), update);
        assert_eq!(p.env.lock_path.exists(), update);
    }
}

// ───────────────────────── updates and listing ───────────────────────

#[tokio::test]
async fn check_updates_honours_ignored_versions_and_list_counts_attention() {
    let p = project();
    installed_v1(&p).await;
    *p.registry.updates.lock().unwrap() = vec![UpdateAnswer {
        kit: KIT.into(),
        current: Some("1.0.0".into()),
        available: Some("1.1.0".into()),
        latest: Some("1.1.0".into()),
        major: false,
        deprecation: None,
        not_found: false,
    }];
    let (cache, changed) = service::check_updates(&p.env, &p.registry, None)
        .await
        .unwrap();
    assert!(changed);
    assert_eq!(cache.kits[KIT].available.as_deref(), Some("1.1.0"));
    let listing = service::list(&p.env).unwrap();
    assert_eq!(listing.attention, 1);
    assert_eq!(listing.kits[0].files.agents, 2);

    let mut lock = KitsLock::read(&p.env.lock_path).unwrap();
    super::apply::set_ignored(&mut lock, KIT, "1.1.0", true).unwrap();
    lock.write(&p.env.lock_path).unwrap();
    let (cache, changed) = service::check_updates(&p.env, &p.registry, None)
        .await
        .unwrap();
    assert!(changed);
    assert_eq!(cache.kits[KIT].available, None);
    assert_eq!(cache.kits[KIT].ignored.as_deref(), Some("1.1.0"));
    assert_eq!(service::list(&p.env).unwrap().attention, 0);
    assert!(
        KitsLock::read(&p.env.lock_path)
            .unwrap()
            .render()
            .unwrap()
            .contains("ignored_versions")
    );
}

#[tokio::test]
async fn get_reports_file_states_and_diff_serves_both_sides() {
    let p = project();
    installed_v1(&p).await;
    let flow = p.env.skills_folder.join("acme/team/tickets/flow.md");
    write(&flow, "# Flow edited\n");
    std::fs::remove_file(p.env.agents_folder.join("reviewer.md")).unwrap();
    let info = service::get(&p.env, &p.registry, KIT, true).await.unwrap();
    assert_eq!(info.installed.files.edited, 1);
    assert_eq!(info.installed.files.missing, 1);
    assert_eq!(info.readme.as_deref(), Some("# team\n"));
    let flow_f = info
        .file_list
        .iter()
        .find(|f| f.path.ends_with("flow.md"))
        .unwrap();
    assert_eq!(flow_f.id, "acme/team/tickets/flow");
    let sides = service::file_sides(&p.env, &p.registry, KIT, &flow_f.path)
        .await
        .unwrap();
    assert_eq!(sides.base.as_deref(), Some(FLOW_V1));
    assert_eq!(sides.local.as_deref(), Some("# Flow edited\n"));
    assert_eq!(sides.state, FileState::Edited);

    // The state comes from the bytes, as `kits::get` counts it: a file that
    // is not UTF-8 is edited (shown lossily), never missing; the kit's own
    // bytes are intact.
    std::fs::write(&flow, b"# Flow \xff\n").unwrap();
    let sides = service::file_sides(&p.env, &p.registry, KIT, &flow_f.path)
        .await
        .unwrap();
    assert_eq!(sides.state, FileState::Edited);
    assert_eq!(sides.local.as_deref(), Some("# Flow \u{fffd}\n"));
    std::fs::write(&flow, FLOW_V1).unwrap();
    let sides = service::file_sides(&p.env, &p.registry, KIT, &flow_f.path)
        .await
        .unwrap();
    assert_eq!(sides.state, FileState::Intact);
}

#[tokio::test]
async fn origins_from_the_lock_feed_agent_sources() {
    let p = project();
    installed_v1(&p).await;
    let index = super::origin::OriginIndex::load(
        KitsLock::read(&p.env.lock_path).unwrap(),
        &p.env.skills_folder,
    );
    let planner = index.classify_project_agent("planner", &p.env.agents_folder.join("planner.md"));
    assert_eq!(planner.kind, SourceKind::Kit);
    assert_eq!(planner.version.as_deref(), Some("1.0.0"));
    write(&p.env.agents_folder.join("planner.md"), "edited");
    let planner = index.classify_project_agent("planner", &p.env.agents_folder.join("planner.md"));
    assert_eq!(planner.modified, Some(true));
}

// ───────────────────────── Claude Code target ────────────────────────

const STORAGE_V1: &str = "---\nname: iii-storage\ndescription: Uploads files to the engine's storage.\n---\n# Storage\n\nStep one.\nStep two.\nStep three.\n";
const STORAGE_V2: &str = "---\nname: iii-storage\ndescription: Uploads files to the engine's storage.\n---\n# Storage\n\nStep one.\nStep two (v2).\nStep three.\n";
const STORAGE_REF: &str = "# Reference\n\nBuckets come from the engine.\n";
const UPLOAD: &str = "# Upload\n\ncurl -T\n";
const DATABASE: &str =
    "---\nname: iii-database\ndescription: Queries the engine's database.\n---\n# Database\n";

fn publish_claude_v1(p: &Project) {
    p.registry.publish(
        "1.0.0",
        &[
            ("skills/claude-code/iii-storage/SKILL.md", STORAGE_V1),
            ("skills/claude-code/iii-storage/reference.md", STORAGE_REF),
            ("skills/claude-code/iii-database/SKILL.md", DATABASE),
        ],
        &[],
    );
}

fn publish_claude_v2(p: &Project) {
    p.registry.publish(
        "1.1.0",
        &[
            ("skills/claude-code/iii-storage/SKILL.md", STORAGE_V2),
            ("skills/claude-code/iii-storage/reference.md", STORAGE_REF),
            ("skills/claude-code/iii-storage/examples/upload.md", UPLOAD),
            ("skills/claude-code/iii-database/SKILL.md", DATABASE),
        ],
        &[],
    );
}

/// A folder decision's text speaks plain words, not the wire values
/// (`overwrite`, `keep`) the app's buttons carry.
fn assert_plain_choice(message: &str) {
    assert!(message.contains("Replace "), "{message}");
    assert!(message.contains(", or keep "), "{message}");
    assert!(!message.contains("overwrite"), "{message}");
    assert!(!message.contains("Choose"), "{message}");
}

fn claude_root(p: &Project) -> PathBuf {
    p.env.claude_skills_folder.clone().unwrap()
}

/// A skill folder this project removed: its files and marker are gone on
/// every platform; the folder itself only on unix, where the marker's lock
/// file is deleted with the lock (elsewhere it stays behind).
fn assert_skill_removed(root: &Path, name: &str) {
    let folder = root.join(name);
    assert!(!folder.join("SKILL.md").exists(), "{name}/SKILL.md");
    assert!(!claude::marker_path(&folder).exists(), "{name} marker");
    // Only a folder that is gone counts as empty: any other error to list
    // it fails the check.
    let left: Vec<String> = match std::fs::read_dir(&folder) {
        Ok(entries) => entries
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n != ".iii-kit.json.lock")
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => panic!("cannot list {}: {e}", folder.display()),
    };
    assert!(left.is_empty(), "{name} still holds {left:?}");
    #[cfg(unix)]
    assert!(!folder.exists(), "{name} folder");
}

/// Another project on the same machine: same Claude Code folder, own lock.
fn neighbour(p: &Project) -> Project {
    let mut other = project();
    other.env.claude_skills_folder = p.env.claude_skills_folder.clone();
    other
}

async fn download(p: &Project, kit: &str, apply: bool) -> super::service::KitPlanResponse {
    service::download_kit(&p.env, &p.registry, &p.compose, kit, apply, timing(), &noop)
        .await
        .unwrap()
}

fn claude_files(plan: &super::plan::Plan) -> Vec<&super::plan::PlanFile> {
    plan.files
        .iter()
        .filter(|f| f.target == Some(FileTarget::ClaudeCode))
        .collect()
}

fn marker_owners(p: &Project, name: &str) -> Vec<String> {
    match claude::read_marker(&claude_root(p).join(name)) {
        claude::MarkerRead::Found(m) => m.owners,
        other => panic!("{other:?}"),
    }
}

fn folder_key(name: &str, d: Decision) -> BTreeMap<String, DecisionInput> {
    [(format!("claude-skills/{name}/"), DecisionInput::Choice(d))].into()
}

#[tokio::test]
async fn claude_install_writes_both_copies_and_records_them() {
    let p = project();
    publish_claude_v1(&p);
    let root = claude_root(&p);

    let planned = download(&p, KIT, false).await;
    let plan = planned.plan.unwrap();
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    assert!(plan.claude_code.enabled);
    assert_eq!(plan.counts.claude_skills, 2);
    assert_eq!(plan.counts.claude_files, 3);
    assert_eq!(plan.counts.skills, 3, "iii copies only");
    let storage = plan
        .files
        .iter()
        .find(|f| f.path == "claude-skills/iii-storage/SKILL.md")
        .unwrap();
    assert_eq!(storage.claude_skill.as_deref(), Some("iii-storage"));
    assert_eq!(storage.id, "iii-storage");
    assert_eq!(storage.source, "skills/claude-code/iii-storage/SKILL.md");
    assert_eq!(storage.default, Some(Decision::Overwrite));
    let json = serde_json::to_value(storage).unwrap();
    assert_eq!(json["target"], "claude_code");
    assert_eq!(json["kind"], "skill");
    let reference = plan
        .files
        .iter()
        .find(|f| f.path == "claude-skills/iii-storage/reference.md")
        .unwrap();
    assert_eq!(reference.id, "iii-storage/reference");
    // Review order: iii skills before Claude Code skills, never mixed.
    let first_claude = plan.files.iter().position(|f| f.target.is_some()).unwrap();
    assert!(first_claude > 0, "ordinary entries come first");
    assert!(
        plan.files[first_claude..]
            .iter()
            .all(|f| f.target.is_some()),
        "no ordinary entry after the first Claude Code one"
    );
    assert!(plan.files.iter().any(|f| f.path
        == "skills/acme/team/claude-code/iii-storage/SKILL.md"
        && f.target.is_none()));

    let out = download(&p, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    let report = out.report.unwrap();
    assert_eq!(report.claude_skills, vec!["iii-database", "iii-storage"]);
    assert!(report.claude_skills_changed && report.skills_changed);
    assert_eq!(
        report.claude_skills_folder.as_deref(),
        Some(root.display().to_string().as_str())
    );
    assert!(report.backups.is_empty());
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
    assert_eq!(read(&root.join("iii-storage/reference.md")), STORAGE_REF);
    assert_eq!(read(&root.join("iii-database/SKILL.md")), DATABASE);
    assert_eq!(
        read(
            &p.env
                .skills_folder
                .join("acme/team/claude-code/iii-storage/SKILL.md")
        ),
        STORAGE_V1
    );
    let lock = KitsLock::read(&p.env.lock_path).unwrap();
    assert_eq!(
        lock.kits[KIT].files["claude-skills/iii-storage/SKILL.md"].sha256,
        sha256_hex(STORAGE_V1.as_bytes())
    );
    assert_eq!(
        marker_owners(&p, "iii-storage"),
        vec![claude::owner_key(&p.env.lock_path)]
    );

    let listing = service::list(&p.env).unwrap();
    assert!(listing.claude_code.enabled && listing.claude_code.detected);
    let files = &listing.kits[0].files;
    assert_eq!(
        (
            files.skills,
            files.claude_skills,
            files.claude_files,
            files.claude_missing
        ),
        (3, 2, 3, 0)
    );
    assert_eq!(files.intact, 6);
    let info = service::get(&p.env, &p.registry, KIT, false).await.unwrap();
    let f = info
        .file_list
        .iter()
        .find(|f| f.path == "claude-skills/iii-storage/SKILL.md")
        .unwrap();
    assert_eq!(f.target, Some(FileTarget::ClaudeCode));
    assert_eq!(f.id, "iii-storage");
    assert_eq!(f.state, FileState::Intact);
    let iii_copy = info
        .file_list
        .iter()
        .find(|f| f.path == "skills/acme/team/claude-code/iii-storage/SKILL.md")
        .unwrap();
    assert_eq!(iii_copy.id, "acme/team/claude-code/iii-storage/index");
    assert!(info.claude_code.enabled);

    assert_eq!(download(&p, KIT, true).await.status, PlanStatus::UpToDate);
}

#[tokio::test]
async fn claude_target_off_installs_iii_copies_then_repairs_when_on() {
    let mut p = project();
    publish_claude_v1(&p);
    let root = claude_root(&p);
    p.env.claude_skills_folder = None;

    let out = download(&p, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    let lock = KitsLock::read(&p.env.lock_path).unwrap();
    assert!(
        lock.kits[KIT]
            .files
            .keys()
            .all(|k| !k.starts_with("claude-skills/"))
    );
    assert!(!root.exists());
    let listing = service::list(&p.env).unwrap();
    assert!(!listing.claude_code.enabled && !listing.claude_code.detected);
    assert_eq!(listing.claude_code.folder, None);

    // Turned on later: the same version is repaired, not "up to date".
    p.env.claude_skills_folder = Some(root.clone());
    let planned = download(&p, KIT, false).await;
    assert_eq!(planned.status, PlanStatus::Planned);
    assert!(
        planned.message.starts_with("Repair acme/team 1.0.0"),
        "{}",
        planned.message
    );
    let out = download(&p, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert!(
        out.message.starts_with("Repaired acme/team 1.0.0"),
        "{}",
        out.message
    );
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
    assert_eq!(download(&p, KIT, true).await.status, PlanStatus::UpToDate);

    // Off again: an update leaves the Claude Code entries and files alone.
    publish_claude_v2(&p);
    p.env.claude_skills_folder = None;
    let out = download(&p, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    let lock = KitsLock::read(&p.env.lock_path).unwrap();
    assert_eq!(lock.kits[KIT].version, "1.1.0");
    assert_eq!(
        lock.kits[KIT].files["claude-skills/iii-storage/SKILL.md"].sha256,
        sha256_hex(STORAGE_V1.as_bytes())
    );
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
}

#[tokio::test]
async fn claude_repair_restores_a_deleted_folder() {
    let p = project();
    publish_claude_v1(&p);
    download(&p, KIT, true).await;
    let root = claude_root(&p);
    std::fs::remove_dir_all(root.join("iii-storage")).unwrap();
    let files = service::list(&p.env).unwrap().kits[0].files.clone();
    assert_eq!((files.claude_files, files.claude_missing), (3, 2));
    let out = download(&p, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
    assert_eq!(read(&root.join("iii-storage/reference.md")), STORAGE_REF);
    assert_eq!(
        service::list(&p.env).unwrap().kits[0].files.claude_missing,
        0
    );
}

#[tokio::test]
async fn claude_adopts_what_another_project_installed() {
    let a = project();
    publish_claude_v1(&a);
    download(&a, KIT, true).await;
    let b = neighbour(&a);
    publish_claude_v1(&b);
    let planned = download(&b, KIT, false).await.plan.unwrap();
    assert!(planned.warnings.is_empty(), "{:?}", planned.warnings);
    assert!(
        claude_files(&planned)
            .iter()
            .all(|f| f.local == LocalState::Intact && f.collision.is_none())
    );
    let out = download(&b, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    let mut owners = vec![
        claude::owner_key(&a.env.lock_path),
        claude::owner_key(&b.env.lock_path),
    ];
    owners.sort();
    assert_eq!(marker_owners(&a, "iii-storage"), owners);
}

#[tokio::test]
async fn claude_shared_folder_newer_wins_older_keeps() {
    let a = project();
    publish_claude_v1(&a);
    download(&a, KIT, true).await;
    let root = claude_root(&a);

    let b = neighbour(&a);
    publish_claude_v1(&b);
    publish_claude_v2(&b);
    let plan = download(&b, KIT, false).await.plan.unwrap();
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    let storage = plan
        .files
        .iter()
        .find(|f| f.path == "claude-skills/iii-storage/SKILL.md")
        .unwrap();
    let c = storage.collision.as_ref().unwrap();
    assert_eq!(c.owner, SourceKind::Kit);
    assert_eq!(c.version.as_deref(), Some("1.0.0"));
    assert_eq!(
        c.project.as_deref(),
        Some(a.root.display().to_string().as_str())
    );
    assert_eq!(c.modified, Some(false));
    assert_eq!(storage.default, Some(Decision::Overwrite));
    let out = download(&b, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert!(
        out.report.unwrap().backups.is_empty(),
        "pristine kit files need no copy"
    );
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V2);

    // A sees who changed its file…
    let info = service::get(&a.env, &a.registry, KIT, false).await.unwrap();
    let f = info
        .file_list
        .iter()
        .find(|f| f.path == "claude-skills/iii-storage/SKILL.md")
        .unwrap();
    assert_eq!(f.state, FileState::Edited);
    let by = f.written_by.as_ref().unwrap();
    assert_eq!(by.project, b.root.display().to_string());
    assert_eq!(by.version.as_deref(), Some("1.1.0"));
    // …and its own update finds the new version already there.
    publish_claude_v2(&a);
    let out = download(&a, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);

    // An older install elsewhere keeps the newer folder by default.
    let c = neighbour(&a);
    publish_claude_v1(&c);
    publish_claude_v2(&c);
    let out = download(&c, "acme/team@1.0.0", true).await;
    assert_eq!(out.status, PlanStatus::Planned);
    let plan = out.plan.unwrap();
    assert!(
        plan.warnings
            .iter()
            .any(|w| w.code == "claude_skill_downgrade")
    );
    let storage = plan
        .files
        .iter()
        .find(|f| f.path == "claude-skills/iii-storage/SKILL.md")
        .unwrap();
    assert_eq!(storage.default, Some(Decision::Keep));
    // Its identical reference.md follows the folder's keep.
    let same = file_of(&plan, "claude-skills/iii-storage/reference.md");
    assert_eq!(same.local, LocalState::Intact);
    assert_eq!(same.default, Some(Decision::Keep));
    assert_eq!(same.options, vec![Decision::Overwrite, Decision::Keep]);
    let marker = read(&root.join("iii-storage/.iii-kit.json"));
    let out = apply(&c, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied);
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V2);
    assert_eq!(read(&root.join("iii-storage/.iii-kit.json")), marker);
}

#[tokio::test]
async fn claude_edited_shared_file_is_a_decision_and_is_backed_up() {
    let a = project();
    publish_claude_v1(&a);
    download(&a, KIT, true).await;
    let root = claude_root(&a);
    write(
        &root.join("iii-storage/reference.md"),
        "# Reference\n\nmy notes\n",
    );

    let b = neighbour(&a);
    publish_claude_v1(&b);
    publish_claude_v2(&b);
    let out = download(&b, KIT, true).await;
    assert_eq!(
        out.status,
        PlanStatus::Planned,
        "an edit is never replaced without review"
    );
    let plan = out.plan.unwrap();
    let edited = plan
        .warnings
        .iter()
        .find(|w| w.code == "claude_skill_edited")
        .unwrap();
    assert_plain_choice(&edited.message);
    let storage: Vec<_> = claude_files(&plan)
        .into_iter()
        .filter(|f| f.claude_skill.as_deref() == Some("iii-storage"))
        .collect();
    assert!(
        storage.iter().all(|f| f.default.is_none()),
        "one decision for the folder"
    );
    assert!(plan.counts.decisions_required >= 3);

    let out = apply(
        &b,
        &plan.plan_id,
        folder_key("iii-storage", Decision::Overwrite),
    )
    .await
    .unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    let report = out.report.unwrap();
    let copy = PathBuf::from(&report.backups["claude-skills/iii-storage/reference.md"]);
    assert!(copy.starts_with(b.root.join(".iii/directory/claude-replaced")));
    assert_eq!(read(&copy), "# Reference\n\nmy notes\n");
    assert!(
        !report
            .backups
            .contains_key("claude-skills/iii-storage/SKILL.md")
    );
    assert_eq!(read(&root.join("iii-storage/reference.md")), STORAGE_REF);
}

/// Project a installed the kit; someone edited one file of the shared
/// folder by hand; project b installs the same version. The folder is one
/// decision, so its untouched `SKILL.md` takes `keep` too.
async fn shared_folder_with_a_hand_edit() -> (Project, Project, super::plan::Plan) {
    let a = project();
    publish_claude_v1(&a);
    download(&a, KIT, true).await;
    write(
        &claude_root(&a).join("iii-storage/reference.md"),
        "# Reference\n\nmy notes\n",
    );
    // An owner that is gone (its project has no kits.lock any more): only a
    // change to the marker would drop it.
    let gone = a.root.join("gone-project");
    std::fs::create_dir_all(&gone).unwrap();
    edit_marker(&a, "iii-storage", |m| {
        m.owners.push(claude::owner_key(&gone.join("kits.lock")))
    });
    let b = neighbour(&a);
    publish_claude_v1(&b);
    let out = download(&b, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Planned, "{}", out.message);
    let plan = out.plan.unwrap();
    assert!(
        plan.warnings.iter().any(|w| w.code == "claude_skill_edited"
            && w.path.as_deref() == Some("claude-skills/iii-storage/")),
        "{:?}",
        plan.warnings
    );
    let skill = file_of(&plan, "claude-skills/iii-storage/SKILL.md");
    assert_eq!(skill.local, LocalState::Intact);
    assert_eq!(skill.options, vec![Decision::Overwrite, Decision::Keep]);
    assert_eq!(skill.default, None, "the folder's decision");
    let edited = file_of(&plan, "claude-skills/iii-storage/reference.md");
    assert_eq!(edited.options, vec![Decision::Overwrite, Decision::Keep]);
    assert_eq!(edited.default, None);
    (a, b, plan)
}

/// A folder `keep` writes nothing in the folder, leaves its marker as it
/// was and records the skill's files `skipped`, whether it is given as the
/// folder key or file by file.
#[tokio::test]
async fn claude_keeping_a_shared_folder_writes_nothing_and_leaves_its_marker() {
    for per_file in [false, true] {
        let (a, b, plan) = shared_folder_with_a_hand_edit().await;
        let root = claude_root(&a);
        let marker = read(&root.join("iii-storage/.iii-kit.json"));
        let decisions = if per_file {
            [
                "claude-skills/iii-storage/SKILL.md",
                "claude-skills/iii-storage/reference.md",
            ]
            .into_iter()
            .map(|path| (path.to_string(), DecisionInput::Choice(Decision::Keep)))
            .collect()
        } else {
            folder_key("iii-storage", Decision::Keep)
        };
        let out = apply(&b, &plan.plan_id, decisions).await.unwrap();
        assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
        let report = out.report.unwrap();
        assert!(
            !report
                .files_written
                .iter()
                .any(|p| p.starts_with("claude-skills/iii-storage/")),
            "{:?}",
            report.files_written
        );
        assert!(report.backups.is_empty(), "{:?}", report.backups);
        assert_eq!(
            read(&root.join("iii-storage/.iii-kit.json")),
            marker,
            "per_file={per_file}"
        );
        assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
        assert_eq!(
            read(&root.join("iii-storage/reference.md")),
            "# Reference\n\nmy notes\n"
        );
        let lock = KitsLock::read(&b.env.lock_path).unwrap();
        for path in [
            "claude-skills/iii-storage/SKILL.md",
            "claude-skills/iii-storage/reference.md",
        ] {
            assert!(lock.kits[KIT].files[path].skipped, "{path}");
        }
        // The folder nobody edited is adopted as before.
        assert!(!lock.kits[KIT].files["claude-skills/iii-database/SKILL.md"].skipped);
        assert!(marker_owners(&a, "iii-database").contains(&claude::owner_key(&b.env.lock_path)));
    }
}

/// Keeping only the edited file leaves the untouched one undecided: the
/// apply refuses rather than rewrite it and make this project an owner.
#[tokio::test]
async fn claude_a_folder_decision_needs_every_file_of_the_skill() {
    let (a, b, plan) = shared_folder_with_a_hand_edit().await;
    let decisions = [(
        "claude-skills/iii-storage/reference.md".to_string(),
        DecisionInput::Choice(Decision::Keep),
    )]
    .into();
    let err = apply(&b, &plan.plan_id, decisions).await.unwrap_err();
    assert!(err.starts_with("D513"), "{err}");
    assert!(
        err.contains("claude-skills/iii-storage/SKILL.md needs a decision"),
        "{err}"
    );
    assert!(!marker_owners(&a, "iii-storage").contains(&claude::owner_key(&b.env.lock_path)));
    // Overwrite decides the whole folder too.
    let out = apply(
        &b,
        &plan.plan_id,
        folder_key("iii-storage", Decision::Overwrite),
    )
    .await
    .unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(
        read(&claude_root(&a).join("iii-storage/reference.md")),
        STORAGE_REF
    );
    assert!(marker_owners(&a, "iii-storage").contains(&claude::owner_key(&b.env.lock_path)));
}

#[tokio::test]
async fn claude_foreign_folder_takes_one_decision_for_all_its_files() {
    let p = project();
    publish_claude_v1(&p);
    let root = claude_root(&p);
    write(&root.join("iii-storage/SKILL.md"), "my own skill\n");

    let out = download(&p, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Planned);
    let plan = out.plan.unwrap();
    let warning = plan
        .warnings
        .iter()
        .find(|w| w.code == "claude_skill_exists")
        .unwrap();
    assert_eq!(warning.path.as_deref(), Some("claude-skills/iii-storage/"));
    assert_plain_choice(&warning.message);
    assert!(
        warning.message.ends_with(
            "Replace it with the kit's skill (its current files are saved under .iii/directory/ \
             in this project), or keep yours: the kit's version is then not installed."
        ),
        "{}",
        warning.message
    );
    let storage: Vec<_> = claude_files(&plan)
        .into_iter()
        .filter(|f| f.claude_skill.as_deref() == Some("iii-storage"))
        .collect();
    assert_eq!(storage.len(), 2);
    for f in &storage {
        assert_eq!(f.default, None, "{}", f.path);
        assert_eq!(f.options, vec![Decision::Overwrite, Decision::Keep]);
        assert_eq!(f.collision.as_ref().unwrap().owner, SourceKind::Local);
    }
    assert_eq!(storage[0].local, LocalState::Occupied);
    assert_eq!(storage[1].local, LocalState::Absent);
    let database = plan
        .files
        .iter()
        .find(|f| f.path == "claude-skills/iii-database/SKILL.md")
        .unwrap();
    assert_eq!(database.default, Some(Decision::Overwrite));

    // Half the folder is refused.
    let mixed: BTreeMap<String, DecisionInput> = [
        (
            "claude-skills/iii-storage/SKILL.md".to_string(),
            DecisionInput::Choice(Decision::Keep),
        ),
        (
            "claude-skills/iii-storage/reference.md".to_string(),
            DecisionInput::Choice(Decision::Overwrite),
        ),
    ]
    .into();
    let err = apply(&p, &plan.plan_id, mixed).await.unwrap_err();
    assert!(
        err.starts_with("D513") && err.contains("same decision"),
        "{err}"
    );

    let out = apply(&p, &plan.plan_id, folder_key("iii-storage", Decision::Keep))
        .await
        .unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), "my own skill\n");
    assert!(!root.join("iii-storage/reference.md").exists());
    assert!(!claude::marker_path(&root.join("iii-storage")).exists());
    assert_eq!(read(&root.join("iii-database/SKILL.md")), DATABASE);
    let lock = KitsLock::read(&p.env.lock_path).unwrap();
    assert!(lock.kits[KIT].files["claude-skills/iii-storage/SKILL.md"].skipped);
    assert!(lock.kits[KIT].files["claude-skills/iii-storage/reference.md"].skipped);
    let files = service::list(&p.env).unwrap().kits[0].files.clone();
    assert_eq!(
        (files.claude_files, files.skipped, files.claude_missing),
        (3, 2, 0)
    );
}

#[tokio::test]
async fn claude_overwrite_keeps_a_copy_outside_the_claude_folder() {
    let p = project();
    publish_claude_v1(&p);
    let root = claude_root(&p);
    write(&root.join("iii-storage/SKILL.md"), "my own skill\n");
    let plan = download(&p, KIT, false).await.plan.unwrap();
    let out = apply(
        &p,
        &plan.plan_id,
        folder_key("iii-storage", Decision::Overwrite),
    )
    .await
    .unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    let report = out.report.unwrap();
    let copy = PathBuf::from(&report.backups["claude-skills/iii-storage/SKILL.md"]);
    assert!(!copy.starts_with(&root));
    assert_eq!(read(&copy), "my own skill\n");
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
    assert_eq!(
        marker_owners(&p, "iii-storage"),
        vec![claude::owner_key(&p.env.lock_path)]
    );
}

#[tokio::test]
async fn claude_folder_rule_holds_for_a_lone_identical_file() {
    let p = project();
    publish_claude_v1(&p);
    let root = claude_root(&p);
    write(&root.join("iii-storage/reference.md"), STORAGE_REF);
    let out = download(&p, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Planned);
    let plan = out.plan.unwrap();
    // Both rows are there: the identical file is not left out of the
    // folder's decision.
    for path in [
        "claude-skills/iii-storage/SKILL.md",
        "claude-skills/iii-storage/reference.md",
    ] {
        assert_eq!(file_of(&plan, path).default, None, "{path}");
    }
}

#[tokio::test]
async fn claude_another_kits_folder_is_never_adopted() {
    let p = project();
    publish_claude_v1(&p);
    let root = claude_root(&p);
    write(&root.join("iii-storage/SKILL.md"), STORAGE_V1);
    write(&root.join("iii-storage/reference.md"), STORAGE_REF);
    write(
        &root.join("iii-storage/.iii-kit.json"),
        r#"{"kit":"acme/other","owners":["/nowhere/kits.lock"]}"#,
    );
    let plan = download(&p, KIT, false).await.plan.unwrap();
    let f = plan
        .files
        .iter()
        .find(|f| f.path == "claude-skills/iii-storage/SKILL.md")
        .unwrap();
    assert_eq!(f.default, None);
    assert_eq!(
        f.collision.as_ref().unwrap().kit.as_deref(),
        Some("acme/other")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn claude_links_and_folders_in_the_way_are_never_touched() {
    let p = project();
    publish_claude_v1(&p);
    let root = claude_root(&p);
    let personal = p.root.join("personal-skill");
    write(&personal.join("SKILL.md"), "personal\n");
    std::fs::create_dir_all(&root).unwrap();
    std::os::unix::fs::symlink(&personal, root.join("iii-storage")).unwrap();
    std::fs::create_dir_all(root.join("iii-database/SKILL.md")).unwrap();

    let out = download(&p, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Planned);
    let plan = out.plan.unwrap();
    let blocked: Vec<_> = plan
        .warnings
        .iter()
        .filter(|w| w.code == "claude_skill_blocked")
        .collect();
    assert_eq!(blocked.len(), 2, "{:?}", plan.warnings);
    for f in claude_files(&plan) {
        assert_eq!(f.options, vec![Decision::Keep], "{}", f.path);
        assert_eq!(f.default, Some(Decision::Keep));
    }
    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&personal.join("SKILL.md")), "personal\n");
    assert!(!personal.join("reference.md").exists());
    assert!(!personal.join(".iii-kit.json").exists());
    assert!(root.join("iii-database/SKILL.md").is_dir());

    // A link that appears after the plan makes the apply re-plan.
    let q = project();
    publish_claude_v1(&q);
    let plan = download(&q, KIT, false).await.plan.unwrap();
    let qroot = claude_root(&q);
    std::fs::create_dir_all(&qroot).unwrap();
    std::os::unix::fs::symlink(&personal, qroot.join("iii-storage")).unwrap();
    let out = apply(&q, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Replanned, "{}", out.message);
    assert_eq!(read(&personal.join("SKILL.md")), "personal\n");
}

#[tokio::test]
async fn claude_remove_keeps_what_another_project_uses() {
    let a = project();
    publish_claude_v1(&a);
    download(&a, KIT, true).await;
    let b = neighbour(&a);
    publish_claude_v1(&b);
    download(&b, KIT, true).await;
    let root = claude_root(&a);

    let out = service::plan_remove(&a.env, &a.compose, KIT).await.unwrap();
    let plan = out.plan.unwrap();
    assert!(
        plan.warnings
            .iter()
            .any(|w| w.code == "claude_skill_shared_remove")
    );
    for f in claude_files(&plan) {
        assert_eq!(f.default, Some(Decision::Keep), "{}", f.path);
        assert!(
            f.note.as_deref().unwrap().contains("also installed by"),
            "{:?}",
            f.note
        );
    }
    let out = apply(&a, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
    assert_eq!(
        marker_owners(&a, "iii-storage"),
        vec![claude::owner_key(&b.env.lock_path)]
    );

    // The last owner's removal deletes the files, the marker and the folders.
    let out = service::plan_remove(&b.env, &b.compose, KIT).await.unwrap();
    let plan = out.plan.unwrap();
    assert!(
        claude_files(&plan)
            .iter()
            .all(|f| f.default == Some(Decision::Remove))
    );
    let out = apply(&b, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_skill_removed(&root, "iii-storage");
    assert_skill_removed(&root, "iii-database");
    assert!(root.is_dir(), "the Claude Code folder itself stays");
}

/// A file another project's install rewrote (it updated the shared folder)
/// is that project's, not an edit: the removal keeps it as shared, with the
/// owner named, as `kits::get` names it in `written_by`. An edit nobody
/// records is still "edited by you".
#[tokio::test]
async fn claude_remove_names_the_project_that_rewrote_a_shared_file() {
    let a = project();
    publish_claude_v1(&a);
    download(&a, KIT, true).await;
    let b = neighbour(&a);
    publish_claude_v1(&b);
    publish_claude_v2(&b);
    let out = download(&b, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    let root = claude_root(&a);
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V2);
    write(&root.join("iii-database/SKILL.md"), "my own notes\n");

    let plan = service::plan_remove(&a.env, &a.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    let b_owner = format!("also installed by {} (1.1.0)", b.root.display());
    let skill = file_of(&plan, "claude-skills/iii-storage/SKILL.md");
    assert_eq!(skill.local, LocalState::Edited, "not this project's bytes");
    assert_eq!(skill.default, Some(Decision::Keep));
    assert_eq!(
        skill.note.as_deref(),
        Some(format!("kept: {b_owner}").as_str())
    );
    let kept: Vec<_> = plan
        .warnings
        .iter()
        .filter(|w| w.code == "edited_file_kept")
        .map(|w| w.path.as_deref().unwrap())
        .collect();
    assert_eq!(kept, vec!["claude-skills/iii-database/SKILL.md"]);
    assert_eq!(
        file_of(&plan, "claude-skills/iii-database/SKILL.md")
            .note
            .as_deref(),
        Some("edited by you")
    );
    let shared = plan
        .warnings
        .iter()
        .find(|w| {
            w.code == "claude_skill_shared_remove"
                && w.path.as_deref() == Some("claude-skills/iii-storage/")
        })
        .unwrap();
    assert!(shared.message.contains(&b_owner), "{}", shared.message);

    let out = apply(&a, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V2);
    assert_eq!(
        marker_owners(&a, "iii-storage"),
        vec![claude::owner_key(&b.env.lock_path)]
    );
}

#[tokio::test]
async fn claude_remove_keeps_a_folder_another_kit_took_over() {
    let p = project();
    publish_claude_v1(&p);
    download(&p, KIT, true).await;
    let root = claude_root(&p);
    write(
        &root.join("iii-storage/.iii-kit.json"),
        r#"{"kit":"acme/other","owners":["/nowhere/kits.lock"]}"#,
    );
    let plan = service::plan_remove(&p.env, &p.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    let w = plan
        .warnings
        .iter()
        .find(|w| w.code == "claude_skill_shared_remove")
        .unwrap();
    assert!(
        w.message.contains("now belongs to acme/other"),
        "{}",
        w.message
    );
    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
    assert!(read(&root.join("iii-storage/.iii-kit.json")).contains("acme/other"));
    assert_skill_removed(&root, "iii-database");
}

#[tokio::test]
async fn claude_unreadable_marker_keeps_files_on_remove() {
    let p = project();
    publish_claude_v1(&p);
    download(&p, KIT, true).await;
    let root = claude_root(&p);
    write(&root.join("iii-storage/.iii-kit.json"), "{broken");
    let plan = service::plan_remove(&p.env, &p.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    // Blocked (§4.8): `keep` only, never offered as a removal.
    let storage: Vec<_> = claude_files(&plan)
        .into_iter()
        .filter(|f| f.claude_skill.as_deref() == Some("iii-storage"))
        .collect();
    assert_eq!(storage.len(), 2);
    for f in storage {
        assert_eq!(f.default, Some(Decision::Keep), "{}", f.path);
        assert_eq!(f.options, vec![Decision::Keep], "{}", f.path);
        assert_eq!(f.local, LocalState::Occupied, "{}", f.path);
        assert!(
            f.note
                .as_deref()
                .unwrap()
                .starts_with("left as it is: its ownership marker cannot be read"),
            "{:?}",
            f.note
        );
    }
    let codes: Vec<_> = plan
        .warnings
        .iter()
        .filter(|w| w.path.as_deref() == Some("claude-skills/iii-storage/"))
        .map(|w| w.code.as_str())
        .collect();
    assert_eq!(codes, vec!["claude_skill_blocked"]);
    let remove = [(
        "claude-skills/iii-storage/SKILL.md".to_string(),
        DecisionInput::Choice(Decision::Remove),
    )]
    .into();
    let err = apply(&p, &plan.plan_id, remove).await.unwrap_err();
    assert!(err.contains("D513"), "{err}");
    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
    assert_eq!(read(&root.join("iii-storage/.iii-kit.json")), "{broken");
    assert_skill_removed(&root, "iii-database");
}

#[tokio::test]
async fn claude_edits_merge_on_update_like_any_kit_file() {
    let p = project();
    publish_claude_v1(&p);
    download(&p, KIT, true).await;
    let root = claude_root(&p);
    let skill = root.join("iii-storage/SKILL.md");
    write(&skill, &format!("{STORAGE_V1}My note.\n"));
    let info = service::get(&p.env, &p.registry, KIT, false).await.unwrap();
    let f = info
        .file_list
        .iter()
        .find(|f| f.path == "claude-skills/iii-storage/SKILL.md")
        .unwrap();
    assert_eq!(f.state, FileState::Edited);
    assert!(f.written_by.is_none());

    publish_claude_v2(&p);
    let out = download(&p, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Planned);
    let plan = out.plan.unwrap();
    let f = plan
        .files
        .iter()
        .find(|f| f.path == "claude-skills/iii-storage/SKILL.md")
        .unwrap();
    assert_eq!(f.local, LocalState::Edited);
    assert_eq!(f.default, Some(Decision::Merged));
    let upload = plan
        .files
        .iter()
        .find(|f| f.path == "claude-skills/iii-storage/examples/upload.md")
        .unwrap();
    assert_eq!(upload.change, Change::Added);
    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    let merged = read(&skill);
    assert!(
        merged.contains("Step two (v2).") && merged.contains("My note."),
        "{merged}"
    );
    assert_eq!(read(&root.join("iii-storage/examples/upload.md")), UPLOAD);
}

#[tokio::test]
async fn claude_invalid_folders_stay_iii_skills_with_a_warning() {
    let p = project();
    p.registry.publish(
        "1.0.0",
        &[
            ("skills/claude-code/iii-storage/SKILL.md", STORAGE_V1),
            ("skills/claude-code/wrong/SKILL.md", STORAGE_V1),
        ],
        &[],
    );
    let plan = download(&p, KIT, false).await.plan.unwrap();
    let w: Vec<_> = plan
        .warnings
        .iter()
        .filter(|w| w.code == "claude_skill_invalid")
        .collect();
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].path.as_deref(), Some("claude-skills/wrong/"));
    assert!(
        plan.files
            .iter()
            .all(|f| f.path != "claude-skills/wrong/SKILL.md")
    );
    assert!(
        plan.files
            .iter()
            .any(|f| f.path == "skills/acme/team/claude-code/wrong/SKILL.md")
    );
    assert_eq!(plan.counts.claude_skills, 1);
}

#[tokio::test]
async fn claude_folder_change_after_planning_replans() {
    let mut p = project();
    publish_claude_v1(&p);
    let plan = download(&p, KIT, false).await.plan.unwrap();
    let moved = p.root.join("elsewhere/skills");
    p.env.claude_skills_folder = Some(moved.clone());
    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Replanned, "{}", out.message);
    assert_eq!(
        out.plan.unwrap().claude_code.folder.as_deref(),
        Some(moved.display().to_string().as_str())
    );
}

// ─────────────── Claude Code target: ownership on update and remove ──────────────

fn other_kits_marker(p: &Project, name: &str) {
    write(
        &claude_root(p).join(name).join(".iii-kit.json"),
        r#"{"kit":"acme/other","owners":["/nowhere/kits.lock"]}"#,
    );
}

fn file_of<'a>(plan: &'a super::plan::Plan, path: &str) -> &'a super::plan::PlanFile {
    plan.files
        .iter()
        .find(|f| f.path == path)
        .unwrap_or_else(|| panic!("{path} is not in the plan"))
}

#[tokio::test]
async fn claude_repair_into_a_folder_without_a_marker_is_a_decision() {
    let p = project();
    publish_claude_v1(&p);
    download(&p, KIT, true).await;
    let root = claude_root(&p);
    // The user replaced the kit's folder with a skill of their own.
    std::fs::remove_dir_all(root.join("iii-storage")).unwrap();
    write(&root.join("iii-storage/SKILL.md"), "my own storage skill\n");

    let out = download(&p, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Planned, "{}", out.message);
    let plan = out.plan.unwrap();
    let w = plan
        .warnings
        .iter()
        .find(|w| w.code == "claude_skill_exists")
        .unwrap();
    assert_eq!(w.path.as_deref(), Some("claude-skills/iii-storage/"));
    assert!(w.message.contains("no ownership marker"), "{}", w.message);
    assert_plain_choice(&w.message);
    assert!(
        w.message
            .contains("or keep it as it is: this kit then stops managing the folder."),
        "{}",
        w.message
    );
    for path in [
        "claude-skills/iii-storage/SKILL.md",
        "claude-skills/iii-storage/reference.md",
    ] {
        let f = file_of(&plan, path);
        assert_eq!(f.default, None, "{path}");
        assert_eq!(f.options, vec![Decision::Overwrite, Decision::Keep]);
    }
    assert_eq!(
        read(&root.join("iii-storage/SKILL.md")),
        "my own storage skill\n"
    );
    assert!(!root.join("iii-storage/.iii-kit.json").exists());

    // Keep: nothing written, no marker, the kit stops managing the folder.
    let out = apply(&p, &plan.plan_id, folder_key("iii-storage", Decision::Keep))
        .await
        .unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(
        read(&root.join("iii-storage/SKILL.md")),
        "my own storage skill\n"
    );
    assert!(!root.join("iii-storage/reference.md").exists());
    assert!(!root.join("iii-storage/.iii-kit.json").exists());
    let lock = KitsLock::read(&p.env.lock_path).unwrap();
    assert!(lock.kits[KIT].files["claude-skills/iii-storage/SKILL.md"].skipped);
    assert!(lock.kits[KIT].files["claude-skills/iii-storage/reference.md"].skipped);
    assert_eq!(download(&p, KIT, true).await.status, PlanStatus::UpToDate);
}

#[tokio::test]
async fn claude_repair_overwrite_takes_a_folder_without_a_marker() {
    let p = project();
    publish_claude_v1(&p);
    download(&p, KIT, true).await;
    let root = claude_root(&p);
    std::fs::remove_dir_all(root.join("iii-storage")).unwrap();
    write(&root.join("iii-storage/SKILL.md"), "my own storage skill\n");
    let plan = download(&p, KIT, false).await.plan.unwrap();
    let out = apply(
        &p,
        &plan.plan_id,
        folder_key("iii-storage", Decision::Overwrite),
    )
    .await
    .unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    let report = out.report.unwrap();
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
    assert_eq!(read(&root.join("iii-storage/reference.md")), STORAGE_REF);
    assert_eq!(
        read(&PathBuf::from(
            &report.backups["claude-skills/iii-storage/SKILL.md"]
        )),
        "my own storage skill\n"
    );
    assert_eq!(
        marker_owners(&p, "iii-storage"),
        vec![claude::owner_key(&p.env.lock_path)]
    );
}

#[tokio::test]
async fn claude_update_into_another_kits_folder_is_a_decision() {
    for choice in [Decision::Keep, Decision::Overwrite] {
        let p = project();
        publish_claude_v1(&p);
        download(&p, KIT, true).await;
        let root = claude_root(&p);
        other_kits_marker(&p, "iii-storage");
        publish_claude_v2(&p);

        let out = download(&p, KIT, true).await;
        assert_eq!(out.status, PlanStatus::Planned, "{}", out.message);
        let plan = out.plan.unwrap();
        let w = plan
            .warnings
            .iter()
            .find(|w| w.code == "claude_skill_exists")
            .unwrap();
        assert!(w.message.contains("acme/other"), "{}", w.message);
        for path in [
            "claude-skills/iii-storage/SKILL.md",
            "claude-skills/iii-storage/examples/upload.md",
        ] {
            let f = file_of(&plan, path);
            assert_eq!(f.default, None, "{path}");
            assert_eq!(
                f.collision.as_ref().unwrap().kit.as_deref(),
                Some("acme/other")
            );
        }
        // The folder of the kit's other skill is still this kit's.
        assert!(
            plan.files
                .iter()
                .all(|f| f.claude_skill.as_deref() != Some("iii-database"))
        );

        let out = apply(&p, &plan.plan_id, folder_key("iii-storage", choice))
            .await
            .unwrap();
        assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
        let marker = read(&root.join("iii-storage/.iii-kit.json"));
        match choice {
            Decision::Keep => {
                assert!(marker.contains("acme/other"), "{marker}");
                assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
                assert!(!root.join("iii-storage/examples").exists());
            }
            _ => {
                assert_eq!(
                    marker_owners(&p, "iii-storage"),
                    vec![claude::owner_key(&p.env.lock_path)]
                );
                assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V2);
                assert_eq!(read(&root.join("iii-storage/examples/upload.md")), UPLOAD);
            }
        }
    }
}

#[tokio::test]
async fn claude_update_never_writes_where_the_marker_cannot_be_read() {
    let p = project();
    publish_claude_v1(&p);
    download(&p, KIT, true).await;
    let root = claude_root(&p);
    write(&root.join("iii-storage/.iii-kit.json"), "{broken");
    publish_claude_v2(&p);
    let out = download(&p, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Planned, "{}", out.message);
    let plan = out.plan.unwrap();
    assert!(
        plan.warnings
            .iter()
            .any(|w| w.code == "claude_skill_blocked" && w.message.contains("cannot be read"))
    );
    for f in claude_files(&plan)
        .into_iter()
        .filter(|f| f.claude_skill.as_deref() == Some("iii-storage"))
    {
        assert_eq!(f.options, vec![Decision::Keep], "{}", f.path);
    }
    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
    assert!(!root.join("iii-storage/examples").exists());
    assert_eq!(read(&root.join("iii-storage/.iii-kit.json")), "{broken");
    // The apply says the marker could not be confirmed.
    let report = out.report.unwrap();
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.code == "claude_marker_not_updated"),
        "{:?}",
        report.warnings
    );
    assert!(out.message.contains("was not updated"), "{}", out.message);

    // An install into such a folder is blocked too.
    let q = neighbour(&p);
    publish_claude_v1(&q);
    let plan = download(&q, KIT, false).await.plan.unwrap();
    assert!(
        plan.warnings
            .iter()
            .any(|w| w.code == "claude_skill_blocked")
    );
}

#[tokio::test]
async fn claude_a_marker_that_changes_after_planning_replans() {
    let p = project();
    publish_claude_v1(&p);
    download(&p, KIT, true).await;
    let root = claude_root(&p);
    publish_claude_v2(&p);
    let plan = download(&p, KIT, false).await.plan.unwrap();
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    other_kits_marker(&p, "iii-storage");
    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Replanned, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
    assert_eq!(
        KitsLock::read(&p.env.lock_path).unwrap().kits[KIT].version,
        "1.0.0"
    );
}

/// An overwrite reviewed against one owner (another kit's marker, or files
/// without one) never takes the folder from someone else: a third kit that
/// took it after the review makes the apply replan.
#[tokio::test]
async fn claude_an_overwrite_takes_a_folder_only_from_the_owner_the_review_saw() {
    for reviewed in [Some("acme/other"), None] {
        let p = project();
        publish_claude_v1(&p);
        download(&p, KIT, true).await;
        let root = claude_root(&p);
        let marker = root.join("iii-storage/.iii-kit.json");
        match reviewed {
            Some(_) => other_kits_marker(&p, "iii-storage"),
            None => std::fs::remove_file(&marker).unwrap(),
        }
        publish_claude_v2(&p);
        let plan = download(&p, KIT, false).await.plan.unwrap();
        let skill = file_of(&plan, "claude-skills/iii-storage/SKILL.md");
        assert_eq!(skill.collision.as_ref().unwrap().kit.as_deref(), reviewed);

        write(
            &marker,
            r#"{"kit":"acme/third","owners":["/nowhere/kits.lock"]}"#,
        );
        let out = apply(
            &p,
            &plan.plan_id,
            folder_key("iii-storage", Decision::Overwrite),
        )
        .await
        .unwrap();
        assert_eq!(
            out.status,
            PlanStatus::Replanned,
            "{reviewed:?}: {}",
            out.message
        );
        assert!(read(&marker).contains("acme/third"));
        assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
        assert!(!root.join("iii-storage/examples").exists());
        let plan = out.plan.unwrap();
        let skill = file_of(&plan, "claude-skills/iii-storage/SKILL.md");
        assert_eq!(
            skill.collision.as_ref().unwrap().kit.as_deref(),
            Some("acme/third")
        );
    }
}

/// A folder key decides the files the version writes; a file the version
/// drops keeps its own choice (`remove` / `keep`), so `overwrite` on a
/// foreign folder that loses a file applies instead of failing.
#[tokio::test]
async fn claude_a_folder_key_leaves_the_files_a_version_drops_to_their_own_choice() {
    let p = project();
    publish_claude_v1(&p);
    download(&p, KIT, true).await;
    let root = claude_root(&p);
    other_kits_marker(&p, "iii-storage");
    p.registry.publish(
        "1.2.0",
        &[
            ("skills/claude-code/iii-storage/SKILL.md", STORAGE_V2),
            ("skills/claude-code/iii-database/SKILL.md", DATABASE),
        ],
        &[],
    );
    let plan = download(&p, KIT, false).await.plan.unwrap();
    let dropped = file_of(&plan, "claude-skills/iii-storage/reference.md");
    assert_eq!(dropped.change, Change::Removed);
    assert_eq!(dropped.default, Some(Decision::Keep));
    assert!(!dropped.options.contains(&Decision::Overwrite));

    let out = apply(
        &p,
        &plan.plan_id,
        folder_key("iii-storage", Decision::Overwrite),
    )
    .await
    .unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V2);
    assert_eq!(read(&root.join("iii-storage/reference.md")), STORAGE_REF);
    assert_eq!(
        marker_owners(&p, "iii-storage"),
        vec![claude::owner_key(&p.env.lock_path)]
    );
    // A folder key no file of the folder can take is still an error.
    let plan = service::plan_remove(&p.env, &p.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    let err = apply(
        &p,
        &plan.plan_id,
        folder_key("iii-storage", Decision::Overwrite),
    )
    .await
    .unwrap_err();
    assert!(
        err.contains("D513") && err.contains("no file of the folder"),
        "{err}"
    );
}

/// A file the removal plan found nobody else recording is not deleted once
/// a project the plan knew about records it too (it updated meanwhile):
/// the apply replans and the file is kept for that project.
#[tokio::test]
async fn claude_remove_replans_when_a_known_owner_starts_recording_a_file() {
    let a = project();
    publish_claude_v1(&a);
    download(&a, KIT, true).await;
    let b = neighbour(&a);
    publish_claude_v1(&b);
    download(&b, KIT, true).await;
    publish_claude_v2(&a);
    assert_eq!(download(&a, KIT, true).await.status, PlanStatus::Applied);
    let root = claude_root(&a);
    let upload = "claude-skills/iii-storage/examples/upload.md";

    let plan = service::plan_remove(&a.env, &a.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    assert_eq!(file_of(&plan, upload).default, Some(Decision::Remove));
    assert_eq!(
        file_of(&plan, "claude-skills/iii-storage/SKILL.md").default,
        Some(Decision::Keep)
    );

    // b, which the plan knew about, updates and records upload.md too.
    publish_claude_v2(&b);
    assert_eq!(download(&b, KIT, true).await.status, PlanStatus::Applied);
    assert!(
        KitsLock::read(&b.env.lock_path).unwrap().kits[KIT]
            .files
            .contains_key(upload)
    );
    let out = apply(&a, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Replanned, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/examples/upload.md")), UPLOAD);

    let plan = out.plan.unwrap();
    assert_eq!(file_of(&plan, upload).default, Some(Decision::Keep));
    let out = apply(&a, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/examples/upload.md")), UPLOAD);
    assert_eq!(
        marker_owners(&a, "iii-storage"),
        vec![claude::owner_key(&b.env.lock_path)]
    );
}

/// A project the plan knew about whose apply is under way (registered, its
/// files written, its `kits.lock` not yet) may be writing a file the plan
/// would delete: the apply replans, and the fresh plan keeps the folder's
/// files for it.
#[tokio::test]
async fn claude_remove_waits_for_a_known_owner_between_its_files_and_its_lock() {
    let a = project();
    publish_claude_v1(&a);
    download(&a, KIT, true).await;
    let b = neighbour(&a);
    publish_claude_v1(&b);
    download(&b, KIT, true).await;
    publish_claude_v2(&a);
    assert_eq!(download(&a, KIT, true).await.status, PlanStatus::Applied);
    let root = claude_root(&a);
    let upload = "claude-skills/iii-storage/examples/upload.md";
    let plan = service::plan_remove(&a.env, &a.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    assert_eq!(file_of(&plan, upload).default, Some(Decision::Remove));

    // b's update to 1.1.0 holds between its file writes and its lock write:
    // registered, upload.md written, kits.lock still at 1.0.0.
    claude::update_owners(
        &root,
        &claude::SkillFolder::of("claude-skills/iii-storage/SKILL.md").unwrap(),
        KIT,
        &b.env.lock_path,
        claude::OwnerOp::Register { take: false },
    )
    .unwrap();
    write(&root.join("iii-storage/examples/upload.md"), UPLOAD);
    assert!(
        !KitsLock::read(&b.env.lock_path).unwrap().kits[KIT]
            .files
            .contains_key(upload)
    );
    let out = apply(&a, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Replanned, "{}", out.message);
    assert!(
        out.message.contains("installing it right now"),
        "{}",
        out.message
    );
    assert_eq!(read(&root.join("iii-storage/examples/upload.md")), UPLOAD);

    let plan = out.plan.unwrap();
    let f = file_of(&plan, upload);
    assert_eq!(f.default, Some(Decision::Keep));
    assert!(
        f.note
            .as_deref()
            .unwrap()
            .contains("installing it right now"),
        "{:?}",
        f.note
    );
    let out = apply(&a, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/examples/upload.md")), UPLOAD);
}

/// An explicit `remove` of a file kept by default because it was edited
/// (nobody else recorded it when the plan was made) is not a choice made
/// knowing it is shared: a known project that records it by now keeps it.
#[tokio::test]
async fn claude_removing_an_edited_file_waits_for_a_known_owner_that_now_records_it() {
    let a = project();
    publish_claude_v1(&a);
    download(&a, KIT, true).await;
    let b = neighbour(&a);
    publish_claude_v1(&b);
    download(&b, KIT, true).await;
    let root = claude_root(&a);
    let reference = "claude-skills/iii-storage/reference.md";
    // b does not record reference.md; a edited it.
    let mut lock = KitsLock::read(&b.env.lock_path).unwrap();
    let recorded = lock
        .kits
        .get_mut(KIT)
        .unwrap()
        .files
        .remove(reference)
        .unwrap();
    lock.write(&b.env.lock_path).unwrap();
    write(&root.join("iii-storage/reference.md"), "my notes\n");

    let plan = service::plan_remove(&a.env, &a.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    let f = file_of(&plan, reference);
    assert_eq!(f.default, Some(Decision::Keep));
    assert_eq!(f.note.as_deref(), Some("edited by you"));
    let remove = || -> BTreeMap<String, DecisionInput> {
        [(
            reference.to_string(),
            DecisionInput::Choice(Decision::Remove),
        )]
        .into()
    };

    // b records reference.md (the same bytes) after the review.
    let mut lock = KitsLock::read(&b.env.lock_path).unwrap();
    lock.kits.get_mut(KIT).unwrap().files.insert(
        reference.to_string(),
        super::lock::LockedFile {
            sha256: sha256_hex(b"my notes\n"),
            ..recorded
        },
    );
    lock.write(&b.env.lock_path).unwrap();
    let out = apply(&a, &plan.plan_id, remove()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Replanned, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/reference.md")), "my notes\n");

    // The fresh plan knows it is shared: removing it now deletes it.
    let plan = out.plan.unwrap();
    let f = file_of(&plan, reference);
    assert!(
        f.note.as_deref().unwrap().contains("also installed by"),
        "{:?}",
        f.note
    );
    let out = apply(&a, &plan.plan_id, remove()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert!(!root.join("iii-storage/reference.md").exists());
}

/// A Claude Code file edited while the apply is busy (here with Compose,
/// after the plan was checked) is read again right before its deletion and
/// kept, with a warning; the other files go.
#[tokio::test]
async fn claude_a_file_edited_during_the_apply_is_kept_instead_of_deleted() {
    let p = project();
    p.registry.publish(
        "1.0.0",
        &[
            ("skills/claude-code/iii-storage/SKILL.md", STORAGE_V1),
            ("skills/claude-code/iii-storage/reference.md", STORAGE_REF),
        ],
        &[("kanban", "^1.4", "1.6.1")],
    );
    compose_declares(&p, "^1.4", "1.6.1");
    let plan = download(&p, KIT, false).await.plan.unwrap();
    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    let root = claude_root(&p);
    let plan = service::plan_remove(&p.env, &p.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    let skill = root.join("iii-storage/SKILL.md");
    let edited = skill.clone();
    *p.compose.on_remove.lock().unwrap() = Some(Box::new(move || {
        std::fs::write(&edited, "edited during the apply\n").unwrap();
    }));
    let out = service::run_apply(
        &p.env,
        &p.registry,
        &p.compose,
        &plan.plan_id,
        &BTreeMap::new(),
        &["kanban".to_string()],
        timing(),
        &noop,
    )
    .await
    .unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    let report = out.report.unwrap();
    let path = "claude-skills/iii-storage/SKILL.md";
    assert!(report.files_kept.iter().any(|f| f == path), "{report:?}");
    assert!(!report.files_removed.iter().any(|f| f == path));
    let w = report
        .warnings
        .iter()
        .find(|w| w.code == "edited_file_kept")
        .unwrap();
    assert_eq!(w.path.as_deref(), Some(path));
    assert_eq!(read(&skill), "edited during the apply\n");
    assert!(!root.join("iii-storage/reference.md").exists());
    assert!(!p.env.lock_path.exists());
}

/// A deletion that fails part-way journals the files already deleted: once
/// the problem is fixed, the same plan resumes instead of calling itself
/// stale because those files are gone.
#[cfg(unix)]
#[tokio::test]
async fn claude_a_failed_deletion_resumes_with_the_same_plan() {
    use std::os::unix::fs::PermissionsExt;
    let p = project();
    publish_claude_v1(&p);
    publish_claude_v2(&p);
    assert_eq!(download(&p, KIT, true).await.status, PlanStatus::Applied);
    let root = claude_root(&p);
    let plan = service::plan_remove(&p.env, &p.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    // SKILL.md is deleted first; examples/upload.md cannot be.
    let examples = root.join("iii-storage/examples");
    std::fs::set_permissions(&examples, std::fs::Permissions::from_mode(0o555)).unwrap();
    if std::fs::write(examples.join("probe"), "").is_ok() {
        // Running as root: permissions cannot make the deletion fail.
        std::fs::set_permissions(&examples, std::fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }
    let err = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap_err();
    std::fs::set_permissions(&examples, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(err.contains("upload.md"), "{err}");
    assert!(!root.join("iii-storage/SKILL.md").exists());
    assert!(examples.join("upload.md").exists());
    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_skill_removed(&root, "iii-storage");
    assert_skill_removed(&root, "iii-database");
}

/// What an interrupted apply had deleted and somebody put back is theirs,
/// also with the bytes the plan saw.
#[cfg(unix)]
#[tokio::test]
async fn claude_a_copy_put_back_after_a_failed_deletion_is_kept() {
    use std::os::unix::fs::PermissionsExt;
    let p = project();
    publish_claude_v1(&p);
    publish_claude_v2(&p);
    assert_eq!(download(&p, KIT, true).await.status, PlanStatus::Applied);
    let root = claude_root(&p);
    let before = read(&root.join("iii-storage/SKILL.md"));
    let plan = service::plan_remove(&p.env, &p.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    // SKILL.md is deleted first; examples/upload.md cannot be.
    let examples = root.join("iii-storage/examples");
    std::fs::set_permissions(&examples, std::fs::Permissions::from_mode(0o555)).unwrap();
    if std::fs::write(examples.join("probe"), "").is_ok() {
        // Running as root: permissions cannot make the deletion fail.
        std::fs::set_permissions(&examples, std::fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }
    let err = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap_err();
    std::fs::set_permissions(&examples, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(err.contains("upload.md"), "{err}");
    assert!(!root.join("iii-storage/SKILL.md").exists());
    assert!(examples.join("upload.md").exists());
    let skill = root.join("iii-storage/SKILL.md");
    write(&skill, &before);
    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&skill), before);
    assert!(!examples.exists());
    let kept = "claude-skills/iii-storage/SKILL.md".to_string();
    assert!(out.report.unwrap().files_kept.contains(&kept));
}

/// [`apply`], with the caller also removing the `kanban` container.
async fn apply_removing_kanban(
    p: &Project,
    plan_id: &str,
    decisions: BTreeMap<String, DecisionInput>,
) -> Result<super::service::KitPlanResponse, String> {
    service::run_apply(
        &p.env,
        &p.registry,
        &p.compose,
        plan_id,
        &decisions,
        &["kanban".to_string()],
        timing(),
        &noop,
    )
    .await
}

/// `true` when permissions cannot make a write in `dir` fail (running as
/// root): the caller skips its test.
#[cfg(unix)]
fn writable_anyway(dir: &Path) -> bool {
    let probe = dir.join("probe");
    let writable = std::fs::write(&probe, "").is_ok();
    let _ = std::fs::remove_file(probe);
    writable
}

/// The journal records what each replacement replaced: an attempt that
/// replaces the reviewed bytes (no copy needed) clears the copy an earlier
/// attempt made of an edit, so a later retry that resumes does not report
/// that copy as what the replacement replaced.
#[cfg(unix)]
#[tokio::test]
async fn claude_a_new_replacement_journals_what_it_replaced() {
    use std::os::unix::fs::PermissionsExt;
    let p = project();
    p.registry.publish(
        "1.0.0",
        &[
            ("skills/claude-code/iii-storage/SKILL.md", STORAGE_V1),
            ("skills/claude-code/iii-storage/reference.md", STORAGE_REF),
        ],
        &[("kanban", "^1.4", "1.6.1")],
    );
    compose_declares(&p, "^1.4", "1.6.1");
    let plan = download(&p, KIT, false).await.plan.unwrap();
    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    p.registry.publish(
        "1.1.0",
        &[
            ("skills/claude-code/iii-storage/SKILL.md", STORAGE_V2),
            ("skills/claude-code/iii-storage/reference.md", STORAGE_REF),
            ("skills/claude-code/iii-storage/examples/upload.md", UPLOAD),
        ],
        &[],
    );
    let plan = download(&p, KIT, false).await.plan.unwrap();
    let root = claude_root(&p);
    let skill = root.join("iii-storage/SKILL.md");
    let examples = root.join("iii-storage/examples");
    // While Compose works: SKILL.md is edited, and examples/ (written after
    // SKILL.md) cannot take files.
    let (edited, blocked) = (skill.clone(), examples.clone());
    *p.compose.on_remove.lock().unwrap() = Some(Box::new(move || {
        std::fs::write(&edited, "edit E\n").unwrap();
        std::fs::create_dir_all(&blocked).unwrap();
        std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o555)).unwrap();
    }));
    // 1: the edit is copied out, SKILL.md replaced, upload.md fails.
    let first = apply_removing_kanban(&p, &plan.plan_id, BTreeMap::new()).await;
    if writable_anyway(&examples) {
        return;
    }
    let err = first.unwrap_err();
    assert!(err.contains("upload.md"), "{err}");
    assert_eq!(read(&skill), STORAGE_V2);
    // 2: the reviewed bytes are back; replaced without a copy, upload.md
    // fails again.
    write(&skill, STORAGE_V1);
    let second = apply_removing_kanban(&p, &plan.plan_id, BTreeMap::new()).await;
    let err = second.unwrap_err();
    assert!(err.contains("upload.md"), "{err}");
    assert_eq!(read(&skill), STORAGE_V2);
    // 3: SKILL.md already holds the kit's bytes; what its replacement
    // replaced (the reviewed bytes) needed no copy.
    std::fs::set_permissions(&examples, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = apply_removing_kanban(&p, &plan.plan_id, BTreeMap::new())
        .await
        .unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    let report = out.report.unwrap();
    assert!(
        !report
            .backups
            .contains_key("claude-skills/iii-storage/SKILL.md"),
        "{:?}",
        report.backups
    );
    assert_eq!(read(&examples.join("upload.md")), UPLOAD);
}

/// A file kept because it changed during the apply is journaled with the
/// bytes it was kept with: once a later failure is fixed, the same plan
/// resumes and keeps it again; a further change to it makes the plan stale.
#[cfg(unix)]
#[tokio::test]
async fn claude_a_kept_edit_resumes_with_the_same_plan() {
    use std::os::unix::fs::PermissionsExt;
    for changed_again in [false, true] {
        let p = project();
        p.registry.publish(
            "1.0.0",
            &[
                ("skills/claude-code/iii-storage/SKILL.md", STORAGE_V1),
                ("skills/claude-code/iii-storage/examples/upload.md", UPLOAD),
                ("skills/claude-code/iii-database/SKILL.md", DATABASE),
            ],
            &[("kanban", "^1.4", "1.6.1")],
        );
        compose_declares(&p, "^1.4", "1.6.1");
        let plan = download(&p, KIT, false).await.plan.unwrap();
        let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
        assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
        let root = claude_root(&p);
        let plan = service::plan_remove(&p.env, &p.compose, KIT)
            .await
            .unwrap()
            .plan
            .unwrap();
        // iii-database is deleted from first: its SKILL.md is edited while
        // Compose works; iii-storage's examples/upload.md cannot be deleted.
        let database = root.join("iii-database/SKILL.md");
        let edited = database.clone();
        *p.compose.on_remove.lock().unwrap() = Some(Box::new(move || {
            std::fs::write(&edited, "edited during the apply\n").unwrap();
        }));
        let examples = root.join("iii-storage/examples");
        std::fs::set_permissions(&examples, std::fs::Permissions::from_mode(0o555)).unwrap();
        if writable_anyway(&examples) {
            std::fs::set_permissions(&examples, std::fs::Permissions::from_mode(0o755)).unwrap();
            return;
        }
        let err = apply_removing_kanban(&p, &plan.plan_id, BTreeMap::new())
            .await
            .unwrap_err();
        std::fs::set_permissions(&examples, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(err.contains("upload.md"), "{err}");
        assert_eq!(read(&database), "edited during the apply\n");

        if changed_again {
            write(&database, "edited again\n");
            let out = apply_removing_kanban(&p, &plan.plan_id, BTreeMap::new())
                .await
                .unwrap();
            assert_eq!(out.status, PlanStatus::Replanned, "{}", out.message);
            assert_eq!(read(&database), "edited again\n");
            continue;
        }
        let out = apply_removing_kanban(&p, &plan.plan_id, BTreeMap::new())
            .await
            .unwrap();
        assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
        let report = out.report.unwrap();
        let path = "claude-skills/iii-database/SKILL.md";
        assert!(report.files_kept.iter().any(|f| f == path), "{report:?}");
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.code == "edited_file_kept" && w.path.as_deref() == Some(path)),
            "{:?}",
            report.warnings
        );
        assert_eq!(read(&database), "edited during the apply\n");
        assert_skill_removed(&root, "iii-storage");
    }
}

/// An edited row says only that it was edited, not that another project
/// records the file: an explicit `remove` of it is not a choice made
/// knowing it is shared, so that project's record keeps it.
#[tokio::test]
async fn claude_removing_an_edited_file_another_project_records_keeps_it() {
    let a = project();
    publish_claude_v1(&a);
    download(&a, KIT, true).await;
    let b = neighbour(&a);
    publish_claude_v1(&b);
    download(&b, KIT, true).await;
    let root = claude_root(&a);
    let reference = "claude-skills/iii-storage/reference.md";
    write(&root.join("iii-storage/reference.md"), "my notes\n");
    let plan = service::plan_remove(&a.env, &a.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    let f = file_of(&plan, reference);
    assert_eq!(f.note.as_deref(), Some("edited by you"));
    assert_eq!(f.default, Some(Decision::Keep));
    let out = apply(
        &a,
        &plan.plan_id,
        [(
            reference.to_string(),
            DecisionInput::Choice(Decision::Remove),
        )]
        .into(),
    )
    .await
    .unwrap();
    assert_eq!(out.status, PlanStatus::Replanned, "{}", out.message);
    assert!(out.message.contains("also installed by"), "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/reference.md")), "my notes\n");
}

/// A shared file the user chose to remove was removed knowing who used it
/// then (b): a project the plan knew in the folder that records the file
/// only by now (c) keeps it, and the fresh plan, which names both, removes
/// it.
#[tokio::test]
async fn claude_removing_a_shared_file_waits_for_an_owner_the_review_did_not_name() {
    let a = project();
    publish_claude_v1(&a);
    download(&a, KIT, true).await;
    let b = neighbour(&a);
    publish_claude_v1(&b);
    download(&b, KIT, true).await;
    let c = neighbour(&a);
    publish_claude_v1(&c);
    download(&c, KIT, true).await;
    let root = claude_root(&a);
    let reference = "claude-skills/iii-storage/reference.md";
    // c does not record reference.md when a's plan is made.
    let mut lock = KitsLock::read(&c.env.lock_path).unwrap();
    let recorded = lock
        .kits
        .get_mut(KIT)
        .unwrap()
        .files
        .remove(reference)
        .unwrap();
    lock.write(&c.env.lock_path).unwrap();
    let plan = service::plan_remove(&a.env, &a.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    let f = file_of(&plan, reference);
    assert_eq!(f.default, Some(Decision::Keep));
    assert!(
        f.note.as_deref().unwrap().contains("also installed by"),
        "{:?}",
        f.note
    );
    let remove = || -> BTreeMap<String, DecisionInput> {
        [(
            reference.to_string(),
            DecisionInput::Choice(Decision::Remove),
        )]
        .into()
    };

    // c records it by now.
    let mut lock = KitsLock::read(&c.env.lock_path).unwrap();
    lock.kits
        .get_mut(KIT)
        .unwrap()
        .files
        .insert(reference.to_string(), recorded);
    lock.write(&c.env.lock_path).unwrap();
    let out = apply(&a, &plan.plan_id, remove()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Replanned, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/reference.md")), STORAGE_REF);

    let plan = out.plan.unwrap();
    let out = apply(&a, &plan.plan_id, remove()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert!(!root.join("iii-storage/reference.md").exists());
    assert!(root.join("iii-storage/SKILL.md").exists());
}

/// What the apply keeps with a plan (who used a folder's files, the
/// backups an earlier attempt made) never shows in the function schemas.
#[test]
fn apply_bookkeeping_stays_out_of_the_function_schemas() {
    let progress = serde_json::to_value(schemars::schema_for!(store::ApplyProgress)).unwrap();
    assert!(progress["properties"].get("written").is_some());
    assert!(
        progress["properties"].get("backups").is_none(),
        "{progress}"
    );
    let view = serde_json::to_value(schemars::schema_for!(claude::FolderView)).unwrap();
    assert!(view["properties"].get("others").is_some());
    assert!(view["properties"].get("shared_by").is_none(), "{view}");
    assert!(view["properties"].get("shared").is_none(), "{view}");
}

#[tokio::test]
async fn claude_a_busy_marker_fails_the_apply_before_anything_is_written() {
    let p = project();
    publish_claude_v1(&p);
    let plan = download(&p, KIT, false).await.plan.unwrap();
    let folder = claude_root(&p).join("iii-storage");
    std::fs::create_dir_all(&folder).unwrap();
    let held = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join(".iii-kit.json.lock"))
        .unwrap();
    held.lock().unwrap();
    let err = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap_err();
    assert!(
        err.starts_with("D517") && err.contains("Nothing was written"),
        "{err}"
    );
    assert!(err.ends_with("again in a moment."), "{err}");
    assert!(!folder.join("SKILL.md").exists());
    assert!(!p.env.lock_path.exists());
    assert!(!p.env.skills_folder.join("acme/team").exists());
    // iii-database registered first; the failure put it back.
    assert!(!claude_root(&p).join("iii-database").exists());
    drop(held);
    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
}

#[tokio::test]
async fn claude_remove_keeps_a_folder_whose_marker_is_gone() {
    let p = project();
    publish_claude_v1(&p);
    download(&p, KIT, true).await;
    let root = claude_root(&p);
    std::fs::remove_file(root.join("iii-storage/.iii-kit.json")).unwrap();
    let plan = service::plan_remove(&p.env, &p.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    let w = plan
        .warnings
        .iter()
        .find(|w| w.code == "claude_skill_shared_remove")
        .unwrap();
    assert!(w.message.contains("no ownership marker"), "{}", w.message);
    assert_eq!(
        file_of(&plan, "claude-skills/iii-storage/SKILL.md").default,
        Some(Decision::Keep)
    );
    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
    assert_skill_removed(&root, "iii-database");
}

#[tokio::test]
async fn claude_owners_that_are_gone_no_longer_keep_files() {
    let a = project();
    publish_claude_v1(&a);
    download(&a, KIT, true).await;
    let root = claude_root(&a);
    // B installs, then its project is deleted (or moved away).
    let b = neighbour(&a);
    publish_claude_v1(&b);
    download(&b, KIT, true).await;
    assert_eq!(marker_owners(&a, "iii-storage").len(), 2);
    std::fs::remove_file(&b.env.lock_path).unwrap();
    // C's kits.lock cannot be read: C may still use the folder.
    let c = neighbour(&a);
    publish_claude_v1(&c);
    download(&c, KIT, true).await;
    write(&c.env.lock_path, "version: [not a lock");

    let plan = service::plan_remove(&a.env, &a.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    let f = file_of(&plan, "claude-skills/iii-storage/SKILL.md");
    assert_eq!(f.default, Some(Decision::Keep));
    assert!(
        f.note.as_deref().unwrap().contains("cannot be read"),
        "{:?}",
        f.note
    );
    let out = apply(&a, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    // B, gone, was dropped from the marker; C stays.
    assert_eq!(
        marker_owners(&a, "iii-storage"),
        vec![claude::owner_key(&c.env.lock_path)]
    );

    // Once C's lock is gone too, a last owner's removal deletes the folder.
    std::fs::remove_file(&c.env.lock_path).unwrap();
    let d = neighbour(&a);
    publish_claude_v1(&d);
    download(&d, KIT, true).await;
    let plan = service::plan_remove(&d.env, &d.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    assert!(
        claude_files(&plan)
            .iter()
            .all(|f| f.default == Some(Decision::Remove)),
        "{:?}",
        plan.warnings
    );
    apply(&d, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_skill_removed(&root, "iii-storage");
}

#[tokio::test]
async fn claude_a_tampered_lock_never_reaches_outside_the_folder() {
    let p = project();
    publish_claude_v1(&p);
    download(&p, KIT, true).await;
    let root = claude_root(&p);
    let parent = root.parent().unwrap().to_path_buf();
    let lock_text = read(&p.env.lock_path);
    let tampered = lock_text.replace(
        "    files:\n",
        &format!(
            "    files:\n      claude-skills/../evil.md:\n        sha256: {}\n      claude-skills/x/../../../escape.md:\n        sha256: {}\n",
            "1".repeat(64),
            "2".repeat(64)
        ),
    );
    assert_ne!(tampered, lock_text);
    write(&p.env.lock_path, &tampered);

    let listing = service::list(&p.env).unwrap();
    let files = &listing.kits[0].files;
    assert_eq!((files.claude_files, files.claude_missing), (3, 0));
    publish_claude_v2(&p);
    let out = download(&p, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    let plan = service::plan_remove(&p.env, &p.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert!(!parent.join(".iii-kit.json").exists());
    assert!(!parent.join(".iii-kit.json.lock").exists());
    assert!(!parent.join("evil.md").exists());
    let left: Vec<_> = std::fs::read_dir(&parent)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, vec![std::ffi::OsString::from("skills")]);
}

#[tokio::test]
async fn claude_target_off_listings_do_not_report_missing_files() {
    let mut p = project();
    publish_claude_v1(&p);
    download(&p, KIT, true).await;
    p.env.claude_skills_folder = None;
    let listing = service::list(&p.env).unwrap();
    let files = &listing.kits[0].files;
    assert_eq!(
        (
            files.claude_skills,
            files.claude_files,
            files.claude_missing,
            files.missing,
            files.intact,
            files.edited
        ),
        (2, 3, 0, 0, 3, 0)
    );
    let info = service::get(&p.env, &p.registry, KIT, false).await.unwrap();
    assert!(
        info.file_list
            .iter()
            .all(|f| !f.path.starts_with("claude-skills/"))
    );
    let blobs = *p.registry.blob_calls.lock().unwrap();
    let err = service::file_sides(
        &p.env,
        &p.registry,
        KIT,
        "claude-skills/iii-storage/SKILL.md",
    )
    .await
    .unwrap_err();
    assert!(err.starts_with("D510") && err.contains("off"), "{err}");
    assert_eq!(
        *p.registry.blob_calls.lock().unwrap(),
        blobs,
        "no registry request for a file that has no side here"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn claude_diff_never_shows_a_link_as_missing() {
    let p = project();
    publish_claude_v1(&p);
    download(&p, KIT, true).await;
    let root = claude_root(&p);
    let mine = p.root.join("mine.md");
    write(&mine, "mine\n");
    std::fs::remove_file(root.join("iii-storage/reference.md")).unwrap();
    std::os::unix::fs::symlink(&mine, root.join("iii-storage/reference.md")).unwrap();
    let sides = service::file_sides(
        &p.env,
        &p.registry,
        KIT,
        "claude-skills/iii-storage/reference.md",
    )
    .await
    .unwrap();
    assert_eq!(sides.state, FileState::Edited);
    assert_eq!(sides.local, None);
    let files = service::list(&p.env).unwrap().kits[0].files.clone();
    assert_eq!((files.edited, files.claude_missing), (1, 0));
}

// ───────────────────────── concurrency (W1-fix2) ─────────────────────────

/// Hold a skill folder's marker lock the way another apply does.
fn hold_marker(p: &Project, name: &str) -> std::fs::File {
    let folder = claude_root(p).join(name);
    std::fs::create_dir_all(&folder).unwrap();
    let held = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join(".iii-kit.json.lock"))
        .unwrap();
    held.lock().unwrap();
    held
}

fn edit_marker(p: &Project, name: &str, edit: impl FnOnce(&mut claude::Marker)) {
    let path = claude::marker_path(&claude_root(p).join(name));
    let mut m = match claude::read_marker(&claude_root(p).join(name)) {
        claude::MarkerRead::Found(m) => m,
        other => panic!("{other:?}"),
    };
    edit(&mut m);
    write(&path, &serde_json::to_string(&m).unwrap());
}

fn no_skipped(p: &Project) -> bool {
    KitsLock::read(&p.env.lock_path).unwrap().kits[KIT]
        .files
        .values()
        .all(|f| !f.skipped)
}

#[tokio::test]
async fn claude_remove_replans_when_another_project_installs_meanwhile() {
    let a = project();
    publish_claude_v1(&a);
    download(&a, KIT, true).await;
    let root = claude_root(&a);
    let plan = service::plan_remove(&a.env, &a.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    assert!(
        claude_files(&plan)
            .iter()
            .all(|f| f.default == Some(Decision::Remove))
    );
    // Another project installs the same kit between the plan and the apply.
    let b = neighbour(&a);
    publish_claude_v1(&b);
    assert_eq!(download(&b, KIT, true).await.status, PlanStatus::Applied);
    let out = apply(&a, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Replanned, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
    assert_eq!(read(&root.join("iii-database/SKILL.md")), DATABASE);
    // The fresh plan keeps them for that project.
    let plan = out.plan.unwrap();
    assert!(
        claude_files(&plan)
            .iter()
            .all(|f| f.default == Some(Decision::Keep))
    );
    let out = apply(&a, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
    assert_eq!(
        marker_owners(&a, "iii-storage"),
        vec![claude::owner_key(&b.env.lock_path)]
    );
}

#[tokio::test]
async fn claude_an_owner_still_installing_keeps_its_files() {
    let a = project();
    publish_claude_v1(&a);
    download(&a, KIT, true).await;
    let root = claude_root(&a);
    let plan = service::plan_remove(&a.env, &a.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    // Another project's apply registered, and has not written its kits.lock yet.
    let b = neighbour(&a);
    assert!(!b.env.lock_path.exists());
    claude::update_owners(
        &root,
        &claude::SkillFolder::of("claude-skills/iii-storage/SKILL.md").unwrap(),
        KIT,
        &b.env.lock_path,
        claude::OwnerOp::Register { take: false },
    )
    .unwrap();
    let out = apply(&a, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Replanned, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
    assert_eq!(read(&root.join("iii-database/SKILL.md")), DATABASE);
    let plan = out.plan.unwrap();
    let f = file_of(&plan, "claude-skills/iii-storage/SKILL.md");
    assert_eq!(f.default, Some(Decision::Keep));
    assert!(
        f.note
            .as_deref()
            .unwrap()
            .contains("installing it right now"),
        "{:?}",
        f.note
    );
    assert_eq!(
        file_of(&plan, "claude-skills/iii-database/SKILL.md").default,
        Some(Decision::Remove)
    );
    let out = apply(&a, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
    assert_skill_removed(&root, "iii-database");
    assert_eq!(
        marker_owners(&a, "iii-storage"),
        vec![claude::owner_key(&b.env.lock_path)]
    );
}

#[tokio::test]
async fn claude_remove_keeps_the_files_of_a_project_that_cannot_be_reached() {
    let a = project();
    publish_claude_v1(&a);
    download(&a, KIT, true).await;
    let root = claude_root(&a);
    // A project on a disk that is not mounted: its folder is not there.
    let away = a
        .env
        .lock_path
        .parent()
        .unwrap()
        .join("unmounted/disk/kits.lock");
    edit_marker(&a, "iii-storage", |m| {
        m.owners.push(away.display().to_string())
    });
    let plan = service::plan_remove(&a.env, &a.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    let f = file_of(&plan, "claude-skills/iii-storage/SKILL.md");
    assert_eq!(f.default, Some(Decision::Keep));
    assert!(
        f.note.as_deref().unwrap().contains("cannot be reached"),
        "{:?}",
        f.note
    );
    let out = apply(&a, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
    assert_eq!(
        marker_owners(&a, "iii-storage"),
        vec![away.display().to_string()]
    );
}

#[tokio::test]
async fn claude_a_busy_marker_is_never_planned_as_kept() {
    let p = project();
    publish_claude_v1(&p);
    download(&p, KIT, true).await;
    publish_claude_v2(&p);
    let held = hold_marker(&p, "iii-storage");
    let err = service::download_kit(&p.env, &p.registry, &p.compose, KIT, true, timing(), &noop)
        .await
        .unwrap_err();
    assert!(
        err.starts_with("D517") && err.contains("no plan was made"),
        "{err}"
    );
    let lock = KitsLock::read(&p.env.lock_path).unwrap();
    assert_eq!(lock.kits[KIT].version, "1.0.0");
    assert!(no_skipped(&p));
    // A remove planned meanwhile is refused the same way.
    let err = service::plan_remove(&p.env, &p.compose, KIT)
        .await
        .unwrap_err();
    assert!(err.starts_with("D517"), "{err}");
    drop(held);
    let out = download(&p, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(
        KitsLock::read(&p.env.lock_path).unwrap().kits[KIT].version,
        "1.1.0"
    );
    assert!(no_skipped(&p));
    assert_eq!(
        read(&claude_root(&p).join("iii-storage/SKILL.md")),
        STORAGE_V2
    );
}

#[tokio::test]
async fn claude_marker_waits_never_block_the_runtime() {
    // A current-thread runtime: the task that lets the marker go runs only
    // while the plan and the apply wait asynchronously.
    let p = project();
    publish_claude_v1(&p);
    download(&p, KIT, true).await;
    publish_claude_v2(&p);
    let held = hold_marker(&p, "iii-storage");
    let release = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        drop(held);
    });
    let plan = download(&p, KIT, false).await.plan.unwrap();
    release.await.unwrap();
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);

    let held = hold_marker(&p, "iii-storage");
    let release = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        drop(held);
    });
    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    release.await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(
        read(&claude_root(&p).join("iii-storage/SKILL.md")),
        STORAGE_V2
    );
}

#[tokio::test]
async fn claude_a_new_identical_file_in_a_foreign_folder_is_a_decision() {
    for choice in [Decision::Keep, Decision::Overwrite] {
        let p = project();
        publish_claude_v1(&p);
        download(&p, KIT, true).await;
        let root = claude_root(&p);
        // The folder lost its marker, and already holds this version's files.
        std::fs::remove_file(root.join("iii-storage/.iii-kit.json")).unwrap();
        write(&root.join("iii-storage/SKILL.md"), STORAGE_V2);
        write(&root.join("iii-storage/examples/upload.md"), UPLOAD);
        publish_claude_v2(&p);
        let planned = download(&p, KIT, true).await;
        assert_eq!(planned.status, PlanStatus::Planned, "{}", planned.message);
        let plan = planned.plan.unwrap();
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.code == "claude_skill_exists"),
            "{:?}",
            plan.warnings
        );
        for path in [
            "claude-skills/iii-storage/SKILL.md",
            "claude-skills/iii-storage/examples/upload.md",
        ] {
            let f = file_of(&plan, path);
            assert_eq!(f.default, None, "{path}");
            assert_eq!(f.options, vec![Decision::Overwrite, Decision::Keep]);
            assert_eq!(f.target, Some(FileTarget::ClaudeCode));
        }
        let out = apply(&p, &plan.plan_id, folder_key("iii-storage", choice))
            .await
            .unwrap();
        assert_eq!(
            out.status,
            PlanStatus::Applied,
            "{choice:?}: {}",
            out.message
        );
        let lock = KitsLock::read(&p.env.lock_path).unwrap();
        let upload = &lock.kits[KIT].files["claude-skills/iii-storage/examples/upload.md"];
        assert_eq!(upload.skipped, choice == Decision::Keep);
        match choice {
            Decision::Keep => assert_eq!(
                claude::read_marker(&root.join("iii-storage")),
                claude::MarkerRead::Missing
            ),
            _ => assert_eq!(
                marker_owners(&p, "iii-storage"),
                vec![claude::owner_key(&p.env.lock_path)]
            ),
        }
        assert_eq!(read(&root.join("iii-storage/examples/upload.md")), UPLOAD);
    }
}

#[tokio::test]
async fn claude_a_failed_registration_puts_the_earlier_ones_back() {
    let p = project();
    publish_claude_v1(&p);
    let root = claude_root(&p);
    // iii-database is another kit's; iii-storage is free.
    other_kits_marker(&p, "iii-database");
    write(&root.join("iii-database/SKILL.md"), "theirs");
    let plan = download(&p, KIT, false).await.plan.unwrap();
    // Before the apply, a third kit claims the empty iii-storage folder.
    write(
        &root.join("iii-storage/.iii-kit.json"),
        r#"{"kit":"acme/third","owners":["/elsewhere/kits.lock"]}"#,
    );
    let out = apply(
        &p,
        &plan.plan_id,
        folder_key("iii-database", Decision::Overwrite),
    )
    .await
    .unwrap();
    assert_eq!(out.status, PlanStatus::Replanned, "{}", out.message);
    // iii-database registered first (taking acme/other's marker): put back.
    match claude::read_marker(&root.join("iii-database")) {
        claude::MarkerRead::Found(m) => {
            assert_eq!(m.kit, "acme/other");
            assert_eq!(m.owners, vec!["/nowhere/kits.lock".to_string()]);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(read(&root.join("iii-database/SKILL.md")), "theirs");
    assert!(!p.env.lock_path.exists());
}

#[tokio::test]
async fn claude_a_leftover_staging_file_does_not_make_a_folder_someones() {
    let p = project();
    publish_claude_v1(&p);
    let folder = claude_root(&p).join("iii-storage");
    write(
        &folder.join(crate::sources::staging_name("SKILL.md")),
        "half a write",
    );
    let out = download(&p, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&folder.join("SKILL.md")), STORAGE_V1);
}

// ───────────────────────── the other coding agents ───────────────────

/// The same project on a machine with Codex: `~/.agents/skills` is a target.
fn with_agents(mut p: Project) -> Project {
    p.env.agents_skills_folder = Some(p.root.join("home/.agents/skills"));
    p.env.agents_readers = vec!["Codex".into()];
    p
}

fn agents_root(p: &Project) -> PathBuf {
    p.env.agents_skills_folder.clone().unwrap()
}

fn lock_of(p: &Project) -> KitsLock {
    KitsLock::read(&p.env.lock_path).unwrap()
}

#[tokio::test]
async fn agents_skills_are_installed_updated_and_removed_beside_claude_codes() {
    let p = with_agents(project());
    publish_claude_v1(&p);
    let (claude, agents) = (claude_root(&p), agents_root(&p));

    let plan = download(&p, KIT, false).await.plan.unwrap();
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    assert_eq!(
        (plan.counts.claude_skills, plan.counts.claude_files),
        (2, 3)
    );
    assert_eq!(
        (plan.counts.agents_skills, plan.counts.agents_skills_files),
        (2, 3)
    );
    assert_eq!(plan.counts.skills, 3, "iii copies only");
    assert_eq!(plan.agents_skills.readers, vec!["Codex"]);
    let copy = plan
        .files
        .iter()
        .find(|f| f.path == "agents-skills/iii-storage/SKILL.md")
        .unwrap();
    assert_eq!(copy.id, "iii-storage");
    assert_eq!(copy.claude_skill, None, "that one names Claude Code's");
    assert_eq!(copy.source, "skills/claude-code/iii-storage/SKILL.md");
    let json = serde_json::to_value(copy).unwrap();
    assert_eq!(json["target"], "agents_skills");
    // Review order: a folder's files together, one agent after the other.
    let order: Vec<_> = plan.files.iter().map(|f| f.target).collect();
    let mut sorted = order.clone();
    sorted.sort();
    assert_eq!(order, sorted);

    let out = download(&p, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    let report = out.report.unwrap();
    assert_eq!(report.agents_skills, vec!["iii-database", "iii-storage"]);
    assert_eq!(report.claude_skills, report.agents_skills);
    assert!(report.agents_skills_changed);
    assert_eq!(
        report.agents_skills_folder.as_deref(),
        Some(agents.display().to_string().as_str())
    );
    for root in [&claude, &agents] {
        assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
        assert_eq!(read(&root.join("iii-storage/reference.md")), STORAGE_REF);
        assert!(claude::marker_path(&root.join("iii-storage")).is_file());
    }
    let files = service::list(&p.env).unwrap().kits[0].files.clone();
    assert_eq!(
        (
            files.agents_skills,
            files.agents_skills_files,
            files.agents_skills_missing,
            files.intact
        ),
        (2, 3, 0, 9)
    );
    let info = service::get(&p.env, &p.registry, KIT, false).await.unwrap();
    assert!(info.agents_skills.enabled);
    assert!(info.file_list.iter().any(|f| {
        f.path == "agents-skills/iii-storage/SKILL.md"
            && f.target == Some(FileTarget::AgentsSkills)
            && f.state == FileState::Intact
    }));
    assert_eq!(download(&p, KIT, true).await.status, PlanStatus::UpToDate);

    // A file deleted from one folder is repaired there.
    std::fs::remove_file(agents.join("iii-storage/reference.md")).unwrap();
    let out = download(&p, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert!(
        out.message.contains("(skills for other coding agents)"),
        "{}",
        out.message
    );
    assert_eq!(read(&agents.join("iii-storage/reference.md")), STORAGE_REF);

    publish_claude_v2(&p);
    let out = download(&p, KIT, true).await;
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    for root in [&claude, &agents] {
        assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V2);
        assert_eq!(read(&root.join("iii-storage/examples/upload.md")), UPLOAD);
    }

    let plan = service::plan_remove(&p.env, &p.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    let out = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    for root in [&claude, &agents] {
        assert_skill_removed(root, "iii-storage");
        assert_skill_removed(root, "iii-database");
    }
}

/// Someone's own skill in one agent's folder is a decision for that folder
/// alone.
#[tokio::test]
async fn agents_skills_are_decided_apart_from_claude_codes() {
    let p = with_agents(project());
    publish_claude_v1(&p);
    let (claude, agents) = (claude_root(&p), agents_root(&p));
    write(&agents.join("iii-storage/SKILL.md"), "mine\n");

    let plan = download(&p, KIT, false).await.plan.unwrap();
    assert_eq!(plan.warnings.len(), 1, "{:?}", plan.warnings);
    assert_eq!(plan.warnings[0].code, "claude_skill_exists");
    assert_eq!(
        plan.warnings[0].path.as_deref(),
        Some("agents-skills/iii-storage/")
    );
    assert_plain_choice(&plan.warnings[0].message);
    assert_eq!(plan.counts.decisions_required, 2);

    // Claude Code's key says nothing about the other folder.
    let refused = apply(&p, &plan.plan_id, folder_key("iii-storage", Decision::Keep)).await;
    assert!(refused.is_err(), "{refused:?}");
    let keep = [(
        "agents-skills/iii-storage/".to_string(),
        DecisionInput::Choice(Decision::Keep),
    )]
    .into();
    let out = apply(&p, &plan.plan_id, keep).await.unwrap();
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert_eq!(read(&agents.join("iii-storage/SKILL.md")), "mine\n");
    assert!(!agents.join("iii-storage/.iii-kit.json").exists());
    assert_eq!(read(&agents.join("iii-database/SKILL.md")), DATABASE);
    assert_eq!(read(&claude.join("iii-storage/SKILL.md")), STORAGE_V1);
    let files = &lock_of(&p).kits[KIT].files;
    assert!(files["agents-skills/iii-storage/SKILL.md"].skipped);
    assert!(!files["claude-skills/iii-storage/SKILL.md"].skipped);

    // Replacing it instead saves what was there, apart from Claude Code's.
    let q = with_agents(project());
    publish_claude_v1(&q);
    write(&agents_root(&q).join("iii-storage/SKILL.md"), "mine\n");
    let plan = download(&q, KIT, false).await.plan.unwrap();
    let replace = [(
        "agents-skills/iii-storage/".to_string(),
        DecisionInput::Choice(Decision::Overwrite),
    )]
    .into();
    let out = apply(&q, &plan.plan_id, replace).await.unwrap();
    let backups = out.report.unwrap().backups;
    let copy = &backups["agents-skills/iii-storage/SKILL.md"];
    assert!(
        Path::new(copy).ends_with(
            Path::new("agents-skills")
                .join("iii-storage")
                .join("SKILL.md")
        ),
        "{copy}"
    );
    assert_eq!(read(Path::new(copy)), "mine\n");
}

/// Two projects share `~/.agents/skills` as they share `~/.claude/skills`:
/// the first to leave takes nothing from the other.
#[tokio::test]
async fn agents_skills_another_project_uses_survive_a_removal() {
    let a = with_agents(project());
    publish_claude_v1(&a);
    download(&a, KIT, true).await;
    let mut b = with_agents(neighbour(&a));
    b.env.agents_skills_folder = a.env.agents_skills_folder.clone();
    publish_claude_v1(&b);
    assert_eq!(download(&b, KIT, true).await.status, PlanStatus::Applied);
    let plan = service::plan_remove(&a.env, &a.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    let paths: Vec<_> = plan
        .warnings
        .iter()
        .filter_map(|w| w.path.as_deref())
        .collect();
    assert!(paths.contains(&"agents-skills/iii-storage/"), "{paths:?}");
    apply(&a, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert_eq!(
        read(&agents_root(&a).join("iii-storage/SKILL.md")),
        STORAGE_V1
    );
    let left = service::list(&b.env).unwrap().kits[0].files.clone();
    assert_eq!(left.missing, 0);
}

/// One folder that is Claude Code's in one project's settings and the other
/// agents' in another's: the marker's owners count all the same.
#[tokio::test]
async fn owners_that_reach_the_folder_as_another_target_count() {
    let a = project();
    publish_claude_v1(&a);
    download(&a, KIT, true).await;
    let mut b = with_agents(project());
    b.env.agents_skills_folder = a.env.claude_skills_folder.clone();
    b.env.claude_skills_folder = None;
    publish_claude_v1(&b);
    assert_eq!(download(&b, KIT, true).await.status, PlanStatus::Applied);
    assert_eq!(marker_owners(&a, "iii-storage").len(), 2);

    for (leaves, stays) in [(&b, &a), (&a, &b)] {
        let plan = service::plan_remove(&leaves.env, &leaves.compose, KIT)
            .await
            .unwrap()
            .plan
            .unwrap();
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.code == "claude_skill_shared_remove"),
            "{:?}",
            plan.warnings
        );
        apply(leaves, &plan.plan_id, BTreeMap::new()).await.unwrap();
        assert_eq!(service::list(&stays.env).unwrap().kits[0].files.missing, 0);
        assert_eq!(
            read(&claude_root(&a).join("iii-storage/SKILL.md")),
            STORAGE_V1
        );
        // Back for the other way round.
        download(leaves, KIT, true).await;
        assert_eq!(marker_owners(&a, "iii-storage").len(), 2);
    }
}

/// An owner whose own targets record different files of the skill: which of
/// them this folder is cannot be told, so every one of them counts.
#[tokio::test]
async fn an_owner_whose_targets_differ_keeps_every_file() {
    let a = with_agents(project());
    publish_claude_v1(&a);
    download(&a, KIT, true).await;
    let mut lock = lock_of(&a);
    let files = &mut lock.kits.get_mut(KIT).unwrap().files;
    files
        .remove("claude-skills/iii-storage/reference.md")
        .unwrap();
    files
        .get_mut("claude-skills/iii-storage/SKILL.md")
        .unwrap()
        .sha256 = "older".into();
    lock.write(&a.env.lock_path).unwrap();

    // This project's Claude Code folder is the other one's shared folder.
    let mut b = project();
    b.env.claude_skills_folder = a.env.agents_skills_folder.clone();
    publish_claude_v1(&b);
    download(&b, KIT, true).await;
    let plan = service::plan_remove(&b.env, &b.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    apply(&b, &plan.plan_id, BTreeMap::new()).await.unwrap();
    let skill = agents_root(&a).join("iii-storage");
    assert_eq!(read(&skill.join("SKILL.md")), STORAGE_V1);
    assert_eq!(read(&skill.join("reference.md")), STORAGE_REF);
}

// ───────────────────────── what installs by itself ───────────────────

const DEFAULT_MD: &str = "---\nname: Default\n---\nYou are an iii agent.\n";

/// A project on a machine with Claude Code and Codex, and a registry that
/// serves the base kit.
fn base_project() -> Project {
    let mut p = with_agents(project());
    p.registry.id = auto::BASE_KIT.into();
    p.registry.publish(
        "0.1.1",
        &[
            ("agents/default.md", DEFAULT_MD),
            ("skills/claude-code/iii-storage/SKILL.md", STORAGE_V1),
        ],
        &[],
    );
    p
}

/// Run everything that is missing; the messages of what was done.
async fn auto_round(p: &Project) -> Vec<String> {
    let mut done = Vec::new();
    for job in auto::jobs(&p.env, &lock_of(p)) {
        let out = auto::run(&p.env, &p.registry, &p.compose, &job, timing())
            .await
            .unwrap();
        if let auto::Outcome::Done(o) = out {
            done.push(o.message);
        }
    }
    done
}

#[tokio::test]
async fn the_base_kit_installs_by_itself_once() {
    let p = base_project();
    // The built-in `default` is the kit's own text: nothing to ask about.
    let plan = download(&p, auto::BASE_KIT, false).await.plan.unwrap();
    assert!(super::plan::auto_applicable(&plan), "{:?}", plan.warnings);
    // That plan is under review now, so the review decides.
    assert!(auto::jobs(&p.env, &lock_of(&p)).is_empty());
    service::discard(&p.env, &plan.plan_id).unwrap();

    assert_eq!(auto_round(&p).await.len(), 1);
    assert_eq!(read(&p.env.agents_folder.join("default.md")), DEFAULT_MD);
    for root in [claude_root(&p), agents_root(&p)] {
        assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V1);
    }
    let lock = lock_of(&p);
    assert_eq!(lock.kits[auto::BASE_KIT].requested, "latest");
    assert!(store::list(&p.env.plans_dir, chrono::Utc::now()).is_empty());

    // Never again, and never an update by itself.
    p.registry
        .publish("0.2.0", &[("agents/default.md", "new\n")], &[]);
    assert!(auto_round(&p).await.is_empty());
    assert_eq!(lock_of(&p), lock);
}

#[tokio::test]
async fn a_removed_base_kit_does_not_come_back_until_it_is_installed_again() {
    let p = base_project();
    auto_round(&p).await;
    let plan = service::plan_remove(&p.env, &p.compose, auto::BASE_KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert!(!p.env.agents_folder.join("default.md").exists());
    assert_eq!(lock_of(&p).removed, vec![auto::BASE_KIT]);
    assert!(auto_round(&p).await.is_empty());

    let out = download(&p, auto::BASE_KIT, true).await;
    assert_eq!(out.status, PlanStatus::Applied, "{}", out.message);
    assert!(lock_of(&p).removed.is_empty());
}

/// Nobody is asked, so nothing of the user's is replaced: not the project's
/// `default`, not the one of all their projects, not a skill of another kit
/// or of theirs.
#[tokio::test]
async fn installing_by_itself_keeps_what_is_already_there() {
    let p = base_project();
    write(&p.env.agents_folder.join("default.md"), "my default\n");
    write(&agents_root(&p).join("iii-storage/SKILL.md"), "my skill\n");
    let theirs = claude_root(&p).join("iii-storage");
    write(&theirs.join("SKILL.md"), STORAGE_V1);
    write(
        &claude::marker_path(&theirs),
        &json!({ "kit": "iii/app-skills", "owners": ["/elsewhere/kits.lock"] }).to_string(),
    );
    assert_eq!(auto_round(&p).await.len(), 1);
    assert_eq!(
        read(&p.env.agents_folder.join("default.md")),
        "my default\n"
    );
    assert_eq!(
        read(&agents_root(&p).join("iii-storage/SKILL.md")),
        "my skill\n"
    );
    match claude::read_marker(&theirs) {
        claude::MarkerRead::Found(m) => assert_eq!(m.kit, "iii/app-skills"),
        other => panic!("{other:?}"),
    }
    let files = lock_of(&p).kits[auto::BASE_KIT].files.clone();
    let kept: Vec<&str> = files
        .iter()
        .filter(|(_, f)| f.skipped)
        .map(|(path, _)| path.as_str())
        .collect();
    assert_eq!(
        kept,
        vec![
            "agents-skills/iii-storage/SKILL.md",
            "agents/default.md",
            "claude-skills/iii-storage/SKILL.md",
        ]
    );
    assert!(auto_round(&p).await.is_empty(), "decided once");

    // The same for any other profile of the kit's with a name of theirs, and
    // the report says what was not written.
    let r = base_project();
    r.registry.publish(
        "0.2.0",
        &[
            ("agents/default.md", DEFAULT_MD),
            ("agents/researcher.md", REVIEWER),
        ],
        &[],
    );
    let mine = r.env.agents_folder.join("researcher.md");
    write(&mine, MINE);
    let out = match auto::run(&r.env, &r.registry, &r.compose, &auto::Job::Base, timing()).await {
        Ok(auto::Outcome::Done(out)) => out.report.unwrap(),
        other => panic!("{other:?}"),
    };
    assert_eq!(read(&mine), MINE);
    assert_eq!(read(&r.env.agents_folder.join("default.md")), DEFAULT_MD);
    assert_eq!(out.files_kept, vec!["agents/researcher.md"]);
    assert_eq!(out.warnings.len(), 1);
    assert_eq!(out.warnings[0].code, "existing_file_kept");
    assert_eq!(
        out.warnings[0].message,
        "iii/base's agents/researcher.md was not written: one is already here (created in this \
         project), and it stays."
    );
    assert!(lock_of(&r).kits[auto::BASE_KIT].files["agents/researcher.md"].skipped);
    assert!(auto_round(&r).await.is_empty(), "decided once");

    let q = base_project();
    write(&q.env.global_agent_roots[0].join("default.md"), "global\n");
    auto_round(&q).await;
    assert!(!q.env.agents_folder.join("default.md").exists());
}

/// Every project on the machine starts from the same kit, so they share the
/// coding agents' copies instead of keeping each other's.
#[tokio::test]
async fn projects_share_the_base_kits_copies() {
    let a = base_project();
    auto_round(&a).await;
    let mut b = with_agents(neighbour(&a));
    b.env.agents_skills_folder = a.env.agents_skills_folder.clone();
    b.registry.id = auto::BASE_KIT.into();
    b.registry.publish(
        "0.2.0",
        &[
            ("agents/default.md", DEFAULT_MD),
            ("skills/claude-code/iii-storage/SKILL.md", STORAGE_V2),
        ],
        &[],
    );
    assert_eq!(auto_round(&b).await.len(), 1);
    let files = &lock_of(&b).kits[auto::BASE_KIT].files;
    assert!(files.values().all(|f| !f.skipped), "{files:?}");
    for root in [claude_root(&a), agents_root(&a)] {
        assert_eq!(read(&root.join("iii-storage/SKILL.md")), STORAGE_V2);
        match claude::read_marker(&root.join("iii-storage")) {
            claude::MarkerRead::Found(m) => assert_eq!(m.owners.len(), 2),
            other => panic!("{other:?}"),
        }
    }
}

/// Something that cannot be read is not free either: a folder in the
/// profile's place, a broken link.
#[tokio::test]
async fn what_cannot_be_read_is_never_replaced() {
    let p = base_project();
    let taken = p.env.agents_folder.join("default.md");
    std::fs::create_dir_all(&taken).unwrap();
    assert_eq!(auto_round(&p).await.len(), 1);
    assert!(taken.is_dir());
    assert!(lock_of(&p).kits[auto::BASE_KIT].files["agents/default.md"].skipped);

    // Not even when a review says to replace it.
    let q = base_project();
    let taken = q.env.agents_folder.join("default.md");
    std::fs::create_dir_all(&taken).unwrap();
    let plan = download(&q, auto::BASE_KIT, false).await.plan.unwrap();
    assert_eq!(plan.warnings[0].code, "agent_overwrite_local");
    let e = apply(
        &q,
        &plan.plan_id,
        choice("agents/default.md", Decision::Overwrite),
    )
    .await
    .unwrap_err();
    assert!(e.contains("agents/default.md cannot be read"), "{e}");
    assert!(taken.is_dir());

    #[cfg(unix)]
    {
        let r = base_project();
        std::fs::create_dir_all(&r.env.global_agent_roots[0]).unwrap();
        let link = r.env.global_agent_roots[0].join("default.md");
        std::os::unix::fs::symlink(r.root.join("not-mounted"), &link).unwrap();
        auto_round(&r).await;
        assert!(!r.env.agents_folder.join("default.md").exists());

        // Nor is a path that cannot be looked at (here a file where the
        // folder should be).
        let r = base_project();
        write(&r.env.global_agent_roots[0], "not a folder\n");
        auto_round(&r).await;
        assert!(!r.env.agents_folder.join("default.md").exists());
    }
}

/// A file someone creates while the kit downloads is theirs: that try stops,
/// and the next one keeps it.
#[tokio::test]
async fn a_file_that_appears_during_the_download_is_kept() {
    for skill in [false, true] {
        let p = base_project();
        let path = if skill {
            claude_root(&p).join("iii-storage/SKILL.md")
        } else {
            p.env.agents_folder.join("default.md")
        };
        p.registry
            .meanwhile
            .lock()
            .unwrap()
            .push((path.clone(), "mine\n".into()));
        let e = auto::run(&p.env, &p.registry, &p.compose, &auto::Job::Base, timing())
            .await
            .unwrap_err();
        assert!(e.contains("changed"), "{e}");
        assert_eq!(read(&path), "mine\n");
        assert!(lock_of(&p).kits.is_empty());

        assert_eq!(auto_round(&p).await.len(), 1);
        assert_eq!(read(&path), "mine\n");
        let kept: Vec<String> = lock_of(&p).kits[auto::BASE_KIT]
            .files
            .iter()
            .filter(|(_, f)| f.skipped)
            .map(|(path, _)| path.clone())
            .collect();
        let name = if skill {
            "claude-skills/iii-storage/SKILL.md"
        } else {
            "agents/default.md"
        };
        assert_eq!(kept, vec![name]);
    }

    // The same for a reviewed plan: it saw nothing there to replace.
    let p = project();
    publish_v1(&p);
    let plan = plan_download(&p, KIT).await.plan.unwrap();
    let path = p.env.agents_folder.join("planner.md");
    p.registry
        .meanwhile
        .lock()
        .unwrap()
        .push((path.clone(), "mine\n".into()));
    let e = apply(&p, &plan.plan_id, BTreeMap::new()).await.unwrap_err();
    assert!(e.contains("agents/planner.md changed on disk"), "{e}");
    assert_eq!(read(&path), "mine\n");
}

/// The engine was killed in the middle: what was written is the kit's, and
/// the journal left behind neither waits for a review nor holds the kit up.
#[tokio::test]
async fn an_interrupted_install_is_picked_up_again() {
    let p = base_project();
    let plan = download(&p, auto::BASE_KIT, false).await.plan.unwrap();
    let mut left = store::load(&p.env.plans_dir, &plan.plan_id)
        .unwrap()
        .unwrap();
    left.auto = true;
    store::save(&p.env.plans_dir, &left).unwrap();
    write(&p.env.agents_folder.join("default.md"), DEFAULT_MD);

    assert!(service::list(&p.env).unwrap().pending.is_empty());
    assert_eq!(auto_round(&p).await.len(), 1);
    assert!(
        store::load(&p.env.plans_dir, &plan.plan_id)
            .unwrap()
            .is_none()
    );
    let files = &lock_of(&p).kits[auto::BASE_KIT].files;
    assert!(files.values().all(|f| !f.skipped), "{files:?}");
}

#[tokio::test]
async fn a_failed_try_leaves_no_plan_behind() {
    let mut p = base_project();
    p.registry.id = "acme/other".into();
    let out = auto::run(&p.env, &p.registry, &p.compose, &auto::Job::Base, timing()).await;
    assert!(out.unwrap_err().starts_with("D510"));
    assert!(store::list(&p.env.plans_dir, chrono::Utc::now()).is_empty());
    assert!(!p.env.lock_path.exists());
    assert_eq!(auto::jobs(&p.env, &lock_of(&p)), vec![auto::Job::Base]);
}

/// The kit came first, Claude Code later: it gets the copies, and nothing
/// else of the kit is touched.
#[tokio::test]
async fn a_coding_agent_that_comes_later_gets_the_copies() {
    let mut p = with_agents(project());
    publish_claude_v1(&p);
    let (claude, agents) = (p.env.claude_skills_folder.take(), agents_root(&p));
    let claude = claude.unwrap();
    download(&p, KIT, true).await;
    // Deleted by the user from the other agents' folder, on purpose.
    std::fs::remove_dir_all(agents.join("iii-database")).unwrap();
    let copies = |p: &Project| -> Vec<auto::Job> {
        auto::jobs(&p.env, &lock_of(p))
            .into_iter()
            .filter(|job| *job != auto::Job::Base)
            .collect()
    };
    assert!(copies(&p).is_empty());

    p.env.claude_skills_folder = Some(claude.clone());
    let jobs = copies(&p);
    assert_eq!(
        jobs,
        vec![auto::Job::Copies {
            kit: KIT.into(),
            version: "1.0.0".into(),
            targets: [FileTarget::ClaudeCode].into(),
        }]
    );
    // A review that starts now puts it off, for as long as it lasts.
    let review = service::plan_remove(&p.env, &p.compose, KIT)
        .await
        .unwrap()
        .plan
        .unwrap();
    assert!(copies(&p).is_empty());
    let out = auto::run(&p.env, &p.registry, &p.compose, &jobs[0], timing()).await;
    assert!(matches!(out, Ok(auto::Outcome::Later)), "{out:?}");
    service::discard(&p.env, &review.plan_id).unwrap();
    assert_eq!(copies(&p), jobs);

    let before = lock_of(&p);
    let out = match auto::run(&p.env, &p.registry, &p.compose, &jobs[0], timing()).await {
        Ok(auto::Outcome::Done(out)) => out,
        other => panic!("{other:?}"),
    };
    assert!(
        out.message.contains("(skills for Claude Code)"),
        "{}",
        out.message
    );
    assert_eq!(read(&claude.join("iii-storage/SKILL.md")), STORAGE_V1);
    assert_eq!(read(&claude.join("iii-database/SKILL.md")), DATABASE);
    assert!(!agents.join("iii-database").exists(), "stays deleted");
    let after = lock_of(&p);
    for (path, file) in &before.kits[KIT].files {
        assert_eq!(after.kits[KIT].files.get(path), Some(file), "{path}");
    }
    assert!(copies(&p).is_empty());

    // A kit whose skills are not valid for them has nothing to copy, ever.
    let q = with_agents(project());
    q.registry.publish(
        "1.0.0",
        &[("skills/claude-code/iii-storage/SKILL.md", "# no name\n")],
        &[],
    );
    let plan = plan_download(&q, KIT).await.plan.unwrap();
    apply(&q, &plan.plan_id, BTreeMap::new()).await.unwrap();
    let out = auto::run(&q.env, &q.registry, &q.compose, &copies(&q)[0], timing()).await;
    assert!(matches!(out, Ok(auto::Outcome::Nothing)), "{out:?}");

    // A kit without skills for coding agents is never looked at.
    let q = with_agents(project());
    publish_v1(&q);
    let plan = plan_download(&q, KIT).await.plan.unwrap();
    apply(&q, &plan.plan_id, BTreeMap::new()).await.unwrap();
    assert!(copies(&q).is_empty());
}
