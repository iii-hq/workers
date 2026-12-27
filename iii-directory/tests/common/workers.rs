//! In-process registration of the `skills` surface against the shared
//! SDK handle.
//!
//! Re-uses the production entry point `iii_skills::functions::register_all`
//! so the BDD scenarios exercise identical code paths. Registration is
//! idempotent (OnceCell) so a second BDD scenario reuses the same
//! handlers; we wipe the per-test `skills_folder` between scenarios so
//! each starts from a clean slate.
//!
//! A wiremock `MockServer` is also booted once-per-binary and the
//! worker is configured with its URL as `registry_url`. Each
//! scenario's download steps register their own routes against this
//! server so the engine path is exercised end-to-end without a real
//! HTTP call.

use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use iii_sdk::IIIClient;
use tokio::sync::OnceCell;
use wiremock::MockServer;

use iii_directory::{
    config::{SharedConfig, SkillsConfig},
    events::{self, ChangeSources},
    functions,
};

pub struct Shared {
    pub cfg: Arc<SkillsConfig>,
    /// The live settings the registered functions read; `cfg` again before
    /// each scenario.
    pub live: SharedConfig,
    /// Kept so step defs can name the change functions the write paths
    /// call.
    #[allow(dead_code)]
    pub sources: ChangeSources,
    /// The skills_folder the configured worker reads + writes against.
    pub skills_folder: PathBuf,
    /// MockServer the worker's `registry_url` points at. Scenarios add
    /// per-test mocks via `mock_server.register(Mock::given(...))`.
    pub mock_server: Arc<MockServer>,
}

static SHARED: OnceCell<Arc<Shared>> = OnceCell::const_new();

/// Idempotent: the first caller registers; subsequent callers reuse.
pub async fn register_all(iii: &Arc<IIIClient>) -> Result<Arc<Shared>> {
    if let Some(s) = SHARED.get() {
        return Ok(s.clone());
    }

    // Build a leaked tempdir that lives for the test binary lifetime.
    let tmp = tempfile::tempdir()?;
    let root = tmp.keep();
    let skills_folder = root.join("skills");
    std::fs::create_dir_all(&skills_folder)?;

    // Boot the mock registry server before registering handlers so the
    // captured cfg already points at the right URL.
    let mock_server = Arc::new(MockServer::start().await);

    let cfg = Arc::new(SkillsConfig {
        skills_folder: skills_folder.to_string_lossy().into_owned(),
        agents_folder: root
            .join("agent-profiles-empty")
            .to_string_lossy()
            .into_owned(),
        global_agents_folder: root
            .join("global-agent-profiles-empty")
            .to_string_lossy()
            .into_owned(),
        // Pin BOTH agent-skills roots inside the tempdir: their defaults
        // resolve to the developer's REAL project/.agents/skills and
        // ~/.agents/skills, which would leak machine-dependent skills into
        // list/index assertions.
        agents_skills_folder: root.join("agents-empty").to_string_lossy().into_owned(),
        global_agents_skills_folder: root
            .join("global-agents-empty")
            .to_string_lossy()
            .into_owned(),
        // The kits' coding agent targets default to the developer's REAL
        // ~/.claude/skills and ~/.agents/skills: pin them inside the tempdir
        // too.
        claude_skills_folder: Some(root.join("claude-skills").to_string_lossy().into_owned()),
        kit_agents_skills_folder: Some(
            root.join("kit-agents-skills")
                .to_string_lossy()
                .into_owned(),
        ),
        registry_url: mock_server.uri(),
        // Pin the install filter off, as tests/e2e/config.yaml does: the
        // fixture namespaces (`ns`, `team-a`, ...) are no installed worker,
        // so on an engine that runs Compose (`compose::status` answers an
        // empty project) the default-on filter would hide every one of them.
        filter_unregistered: false,
        ..SkillsConfig::default()
    });
    let sources = events::register_all(iii);
    // `register_all` reads the live (hot-reloadable) handle; wrap a snapshot.
    // `Shared.cfg` keeps the plain `Arc<SkillsConfig>` the step defs assert on.
    let cfg_handle = (*cfg).clone().into_shared();
    functions::register_all(iii, &cfg_handle, &sources);

    // Give the SDK a beat to publish the function registrations before
    // scenarios start calling them.
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;

    let shared = Arc::new(Shared {
        cfg,
        live: cfg_handle,
        sources,
        skills_folder,
        mock_server,
    });
    let _ = SHARED.set(shared.clone());
    Ok(shared)
}

pub fn shared() -> Option<Arc<Shared>> {
    SHARED.get().cloned()
}

/// Wipe the per-test skills_folder between scenarios so leftover files
/// from one scenario don't pollute the next.
pub fn reset_fs(skills_folder: &Path) {
    let _ = std::fs::remove_dir_all(skills_folder);
    let _ = std::fs::create_dir_all(skills_folder);
}

/// Reset the wiremock server's registered routes between scenarios so
/// one scenario's mocks don't leak into the next.
pub async fn reset_mocks(server: &MockServer) {
    server.reset().await;
}
