//! `iii-directory` binary entry.
//!
//! Boot sequence:
//!   1. Parse CLI / load YAML config (with fallback to defaults).
//!   2. Connect to the iii engine over WebSocket.
//!   3. Register the change functions
//!      `directory::skills::on-change` /
//!      `directory::system-prompts::on-change` /
//!      `directory::agents::on-change` / `directory::kits::on-change`.
//!   4. Register every public function against the engine — every
//!      registration sits under `directory::*` (search, skills, system
//!      prompts, agents, registry, and one engine-info wrapper).
//!   5. (Optional) Run a boot reconcile for missing or outdated skills, and run its
//!      worker pass again whenever a worker connects (it observes
//!      `engine::on-workers-changed`), so workers added later get theirs.
//!   6. Start the filesystem watch so external edits under the directory
//!      roots call the matching `on-change` (best-effort, never fatal).
//!   7. Sleep on Ctrl+C, then `shutdown_async` cleanly.
//!
//! Write paths are `directory::skills::download*` (bulk materialization)
//! and `directory::skills::{update,create,delete}` /
//! `directory::system-prompts::{update,create,delete}` /
//! `directory::agents::{update,create,delete}` (single-file edits). Read-side
//! surfaces include search, skills, system prompts, agents, and registry.
//! Filesystem content comes from the configured `skills_folder`
//! on disk (plus the read-only `agents_skills_folder` for system-installed
//! agent skills); registry calls proxy the public registry over HTTP. Engine
//! introspection is native, with `directory::engine::functions::info` retained
//! as a narrow wrapper for restricted callers.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use anyhow::{Context, Result};
use clap::Parser;
use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{Capture, IIIClient, InitOptions, RegisterFunction, Source, register_worker};
use serde_json::Value;

use iii_directory::config::{FunctionSearchMode, SharedConfig, SkillsConfig};
use iii_directory::events::ChangeSources;
use iii_directory::functions::download::{
    ClassifiedInput, InFlightGuard, download_worker_skills, fan_out, reconcile_decision,
    refresh_decision,
};
use iii_directory::functions::registry::RegistryCache;
use iii_directory::functions::search::call_namespace;
use iii_directory::functions::search_index::ToolSchema;
use iii_directory::functions::skills::{
    ENGINE_NAMESPACE, RegisteredWorkersCache, compose_status_request, make_registered_cache,
};
use iii_directory::sources::registry::VersionSpec;
use iii_directory::{configuration, events, functions, manifest};

#[derive(Parser, Debug)]
#[command(
    name = "iii-directory",
    about = "Engine introspection, workers registry proxy, filesystem-backed skills, system prompts, and agent profiles, plus lexical function search with a conditional pre-generate hint."
)]
struct Cli {
    /// Optional YAML seed used to populate `initial_value` on the first
    /// `configuration::register`. After first boot the authoritative config
    /// lives in the `configuration` worker under id `iii-directory`.
    #[arg(long)]
    config: Option<String>,

    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,

    #[arg(long)]
    manifest: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();

    if cli.manifest {
        let m = manifest::build_manifest();
        println!("{}", serde_json::to_string_pretty(&m).unwrap());
        return Ok(());
    }

    // Connect to the engine first so the configuration RPCs are reachable.
    let iii = register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                name: "iii-directory".to_string(),
                os: std::env::consts::OS.to_string(),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    );
    let iii = Arc::new(iii);

    // Optional YAML seed used only to populate `initial_value` on the first
    // `configuration::register`.
    let seed = match cli.config.as_deref() {
        Some(path) => match SkillsConfig::from_file(path) {
            Ok(cfg) => {
                tracing::info!(path = %path, "loaded seed config for initial registration");
                Some(cfg)
            }
            Err(e) => {
                tracing::warn!(
                    path = %path,
                    error = %e,
                    "failed to load seed config; relying on existing configuration entry"
                );
                None
            }
        },
        None => None,
    };

    // Register the schema (+ seed) and fetch the authoritative, env-expanded
    // value from the `configuration` worker.
    configuration::register_config(&iii, seed.as_ref())
        .await
        .map_err(anyhow::Error::msg)
        .context("registering iii-directory configuration schema")?;
    let cfg = configuration::fetch_config(&iii)
        .await
        .map_err(anyhow::Error::msg)
        .context("loading iii-directory configuration")?;
    // The engine answered, so the SDK's tracer provider is in place.
    iii_quiet_traces::install(&functions::mine::UNTRACED);

    tracing::info!(
        skills_folder = %cfg.resolved_skills_folder().display(),
        local_skills_folder = %cfg.local_skills_folder().display(),
        agents_folder = %cfg.resolved_agents_folder().display(),
        registry_url = %cfg.registry_base(),
        filter_unregistered = cfg.filter_unregistered,
        auto_download = cfg.auto_download,
        "loaded configuration from the configuration worker"
    );

    // Shared, hot-reloadable state. Topology is captured at boot; tunable
    // fields live in `cfg_handle` (swapped on reload) and the shared
    // `cache_ttl_ms` cell read by both caches.
    let boot_topology = cfg.topology();
    let function_search_model_path = cfg.resolved_function_search_model_path();
    // MiniLM is compiled only for targets with a pinned ONNX Runtime (see
    // build.rs); elsewhere Hybrid serves BM25 and neither a download
    // nor a missing-bundle warning helps.
    let minilm_supported = cfg!(minilm);
    if !minilm_supported && cfg.function_search_mode != FunctionSearchMode::Lexical {
        tracing::info!(
            mode = ?cfg.function_search_mode,
            target = env!("TARGET"),
            "no pinned ONNX Runtime for this target; this build serves BM25 only"
        );
    }
    // A missing bundle is fetched in the background AFTER the functions are
    // registered (below): ~180 MB must never sit between boot and
    // `directory::*` being callable. BM25 serves until the index is built.
    let bundle_ready = function_search_model_path
        .as_deref()
        .is_some_and(functions::search_semantic::bundle_complete);
    let download_bundle = minilm_supported
        && cfg.function_search_mode != FunctionSearchMode::Lexical
        && cfg.function_search_model_download
        && function_search_model_path.is_some()
        && !bundle_ready;
    if minilm_supported && !download_bundle {
        iii_directory::config::warn_if_search_mode_lacks_model(
            cfg.function_search_mode,
            function_search_model_path.is_some(),
            bundle_ready,
        );
    }
    let auto_download = cfg.auto_download;
    let cache_ttl_ms = Arc::new(AtomicU64::new(cfg.registry_cache_ttl_ms));
    let registered_cache = make_registered_cache(cache_ttl_ms.clone());
    let registry_cache = RegistryCache::new_shared(cache_ttl_ms.clone());
    let cfg_handle: SharedConfig = cfg.into_shared();

    // The change functions come first: the write functions call them on
    // success.
    let sources = events::register_all(&iii);
    functions::register_all_with_cache(
        &iii,
        &cfg_handle,
        &sources,
        &registered_cache,
        registry_cache.clone(),
    );
    functions::log_fs_health(&cfg_handle.load_full());

    // Function search: register directory::search_functions + its internal
    // hook/preview/listener, load the engine-catalog snapshot in the background
    // (best effort — the engine::on-functions-changed observer refreshes it),
    // and reconcile the pre-generate hint observer with the inject_hint knob.
    let search_catalog = functions::search::CatalogCell::default();
    let semantic =
        functions::search_semantic::SemanticSearch::new(function_search_model_path.clone());
    // Keep an installed model ready for the judge's Hybrid fallback as well.
    semantic.set_enabled(cfg_handle.load().function_search_mode != FunctionSearchMode::Lexical);
    let search_deps = functions::search::Deps {
        config: cfg_handle.clone(),
        catalog: search_catalog.clone(),
        sessions: Arc::default(),
        registry_cache: registry_cache.clone(),
        semantic: semantic.clone(),
        judge: functions::search_judge::JudgeSearch::new(iii.clone()),
        registered_workers: Some(registered_cache.clone()),
        iii: Some(iii.clone()),
    };
    functions::search::start(&iii, &search_deps);
    // The same model, as router::embed's local embedder.
    functions::embed_provider::register(&iii, &semantic);
    // The judge's context window (compact options, tournament) follows the
    // hub's default provider: re-read it as soon as the hub's configuration
    // changes instead of when the cache expires. The judge worker is
    // optional and `follow` retries `judge::configuration-id` every 5 s until
    // it answers: on a project without the judge every miss is an engine
    // `Function not found` ERROR. So the follow starts only once the hub's
    // entry point is in the discovery catalog, which
    // engine::on-functions-changed keeps fresh: the wait costs no engine call.
    let judge = search_deps.judge.clone();
    let follower = iii.clone();
    let judge_catalog = search_catalog.clone();
    let own = search_deps.own_namespace();
    tokio::spawn(async move {
        while !judge_hub_installed(&judge_catalog.read().await, &own) {
            tokio::time::sleep(JUDGE_HUB_CHECK_INTERVAL).await;
        }
        match iii_config_client::follow(
            &follower,
            "judge",
            "directory::on-judge-config-change",
            "Internal: re-read the judge's context window when the judge hub's configuration changes.",
        )
        .await
        {
            Ok(mut hub) => {
                while hub.changed().await.is_ok() {
                    judge.forget_window();
                }
            }
            Err(reason) => {
                tracing::debug!(reason, "judge hub configuration not followed; the window cache expires on its own")
            }
        }
    });
    if download_bundle {
        let root = function_search_model_path.clone().expect("checked above");
        let catalog = search_catalog.clone();
        tokio::spawn(async move {
            tracing::info!(
                path = %root.display(),
                "downloading the pinned MiniLM search bundle in the background (first run, \
                 ~180 MB, every file verified by length and SHA-256); BM25 serves meanwhile"
            );
            functions::search_semantic::download_until_ready(&semantic, &root, || {
                functions::search_semantic::download_bundle(&root)
            })
            .await;
            let tools = catalog.read().await;
            semantic.rebuild(tools.clone());
        });
    }
    let hint_observer = iii_directory::hook::HintObserverSlot::default();
    iii_directory::hook::apply(&iii, &hint_observer, cfg_handle.load().inject_hint);

    // Injectable console UI: the directory editor page, the
    // directory::* function-call renderer, and the configuration form.
    iii_directory::ui::register(&iii);

    // Auto-download: boot reconcile, then the worker pass again on every
    // worker connection (observed). Wired from the boot value of
    // `auto_download` (a topology field — changing it requires a restart).
    if auto_download {
        let in_flight = Arc::new(InFlightGuard::new());
        setup_auto_download(&iii, &cfg_handle, &registered_cache, &in_flight, sources);
        spawn_boot_reconcile(
            iii.clone(),
            cfg_handle.clone(),
            registered_cache.clone(),
            in_flight,
            sources,
        );
    }

    // Observe configuration changes so tunable fields hot-reload.
    let state = configuration::SharedState::new(
        cfg_handle.clone(),
        cache_ttl_ms,
        registry_cache,
        registered_cache,
        boot_topology,
        hint_observer,
        search_deps.clone(),
    );
    configuration::observe_config_changes(&iii, state);

    // Filesystem watch: external edits under the directory roots call the
    // matching on-change with { op: "external" }. Failure to start is a
    // degradation (tabs refresh on interaction only), never fatal.
    let cfg_now = cfg_handle.load_full();
    let mut watch_roots = vec![iii_directory::watch::WatchRoot {
        path: cfg_now.resolved_skills_folder(),
        kind: iii_directory::watch::WatchRootKind::Directory,
    }];
    let local_root = cfg_now.local_skills_folder();
    if local_root != watch_roots[0].path {
        watch_roots.push(iii_directory::watch::WatchRoot {
            path: local_root,
            kind: iii_directory::watch::WatchRootKind::Directory,
        });
    }
    // Profile roots: the read-write project root is always watched; the
    // user-global `~/.iii/agents` root only when it already exists — this
    // worker edits profiles there in place but never materializes the
    // directory itself. A directory already watched under another kind is
    // added again under this one: its edits must reach both change functions.
    for (i, profiles_root) in cfg_now.resolved_agents_roots().into_iter().enumerate() {
        if i > 0 && !profiles_root.is_dir() {
            continue;
        }
        watch_roots.push(iii_directory::watch::WatchRoot {
            path: profiles_root,
            kind: iii_directory::watch::WatchRootKind::AgentProfiles,
        });
    }
    // The agent-skills roots (project + user-global) are watched only when
    // they already exist: they are owned by external agent tooling. This
    // worker never writes in them, except the skill folders kits copy to
    // `~/.agents/skills` for the other coding agents (`kits::claude`), which
    // the skills list leaves out.
    for agent_skills_root in cfg_now.resolved_agents_skills_roots() {
        if agent_skills_root.is_dir() {
            watch_roots.push(iii_directory::watch::WatchRoot {
                path: agent_skills_root,
                kind: iii_directory::watch::WatchRootKind::AgentSkills,
            });
        }
    }
    let watch_iii = iii.clone();
    let rt = tokio::runtime::Handle::current();
    let _fs_watch = match iii_directory::watch::spawn_fs_watch(watch_roots, move |kind| {
        let source = match kind {
            iii_directory::fs_source::SourceKind::Skill => sources.skills,
            iii_directory::fs_source::SourceKind::SystemPrompt => sources.system_prompts,
            iii_directory::fs_source::SourceKind::Agent => sources.agents,
        };
        let iii = watch_iii.clone();
        rt.spawn(async move {
            events::emit(&iii, source, serde_json::json!({ "op": "external" })).await;
        });
    }) {
        Ok(h) => {
            tracing::info!("fs watch active on directory roots");
            Some(h)
        }
        Err(e) => {
            tracing::warn!(error = %e, "fs watch disabled");
            None
        }
    };

    tracing::info!("iii-directory ready");

    tokio::signal::ctrl_c().await?;
    tracing::info!("iii-directory shutting down");
    iii.shutdown_async().await;
    Ok(())
}

/// What `directory::__on_workers_changed` receives: the `Observed` envelope
/// of an `engine::on-workers-changed` call, captured as output. Only the
/// event's `event` is read; declared as a struct so the function publishes a
/// typed schema.
#[derive(Debug, Default, serde::Deserialize, schemars::JsonSchema)]
struct WorkersChanged {
    #[serde(default)]
    output: WorkerChange,
}

/// The `engine::on-workers-changed` event (the observed call's output).
#[derive(Debug, Default, serde::Deserialize, schemars::JsonSchema)]
struct WorkerChange {
    #[serde(default)]
    event: String,
}

impl WorkersChanged {
    /// A connection is when a worker Compose just added comes up; its
    /// metadata update and every disconnect bring no new worker.
    fn is_connect(&self) -> bool {
        self.output.event == "worker_connected"
    }
}

#[derive(Debug, serde::Serialize, schemars::JsonSchema)]
struct WorkersChangedAck {
    ok: bool,
}

/// The engine's worker connection events.
const WORKERS_ON_CHANGED_FN: &str = "engine::on-workers-changed";

/// The judge hub's public entry point: once it is in the discovery catalog the
/// optional `judge` worker is installed and its configuration can be followed.
const JUDGE_HUB_FN: &str = "judge::evaluate";

/// How often the judge-config follower re-reads the local catalog for the hub.
const JUDGE_HUB_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

/// Whether the judge hub is installed where this worker (in `own`) calls it
/// unqualified, by its entry point in `catalog`.
fn judge_hub_installed(catalog: &[ToolSchema], own: &str) -> bool {
    // shortcut: config-client follow() takes no namespace, so a judge hub in another namespace is not followed and its window cache just expires; add a namespace to follow() if that matters.
    call_namespace(catalog, JUDGE_HUB_FN, own) == Some(None)
}

/// Register the internal `directory::__on_workers_changed` handler and
/// observe `engine::on-workers-changed` with it: each worker connection
/// re-runs the boot reconcile's worker pass over `compose::status`, which
/// skips every namespace already on disk and every worker version already
/// tried.
fn setup_auto_download(
    iii: &Arc<IIIClient>,
    cfg: &SharedConfig,
    cache: &Arc<RegisteredWorkersCache>,
    in_flight: &Arc<InFlightGuard>,
    sources: ChangeSources,
) {
    let iii_inner = iii.clone();
    let cfg_inner = cfg.clone();
    let cache_inner = cache.clone();
    let in_flight_inner = in_flight.clone();

    iii.register_function(
        "directory::__on_workers_changed",
        RegisterFunction::new_async(move |change: WorkersChanged| {
            let iii = iii_inner.clone();
            let cfg = cfg_inner.load_full();
            let cache = cache_inner.clone();
            let in_flight = in_flight_inner.clone();
            async move {
                // The installed set may have changed; the next read refetches it.
                cache.invalidate().await;
                if change.is_connect() {
                    // Off the observer's path: a download takes seconds.
                    tokio::spawn(async move {
                        let status = match iii.call(compose_status_request(10_000)).await {
                            Ok(status) => status,
                            Err(e) => {
                                tracing::debug!(error = %e, "compose::status unavailable; no worker pass");
                                return;
                            }
                        };
                        let notify = Some((iii.as_ref(), &sources));
                        if worker_pass(&cfg, &in_flight, &status, notify).await > 0 {
                            cache.invalidate().await;
                        }
                    });
                }
                Ok::<_, Error>(WorkersChangedAck { ok: true })
            }
        })
        .description("Internal: auto-download the skills of workers added after boot.")
        .metadata(serde_json::json!({ "internal": true })),
    );

    // Every event, unfiltered: each one invalidates the installed set. The
    // observer stays `pending` until the engine source is registered, and
    // lives as long as the worker's connection.
    let handle = iii.observe(workers_changed_source(), "directory::__on_workers_changed");
    tracing::info!(
        observer_id = handle.id(),
        "observing worker connections for auto-download"
    );
}

/// Every `engine::on-workers-changed` call, unfiltered.
fn workers_changed_source() -> Source {
    Source::function(WORKERS_ON_CHANGED_FN).capture([Capture::Output])
}

/// The `(container, version)` pairs of a `compose::status` reply; the
/// version is empty when Compose reports none. `None` without a
/// `containers` array.
fn worker_versions(status: &Value) -> Option<Vec<(String, String)>> {
    let containers = status.get("containers")?.as_array()?;
    Some(
        containers
            .iter()
            .filter_map(|c| {
                let name = c.get("container")?.as_str()?;
                let version = c
                    .get("version")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                Some((name.to_string(), version.to_string()))
            })
            .collect(),
    )
}

/// Where a download reports the change; `None` (the tests) reports nothing.
type Notify<'a> = Option<(&'a IIIClient, &'a ChangeSources)>;

/// A worker connection's pass over `compose::status`. Only a worker version
/// this process has not tried reaches the registry, so a connection that
/// adds no worker (an `iii call` client, a browser tab) asks it nothing.
async fn worker_pass(
    cfg: &SkillsConfig,
    in_flight: &Arc<InFlightGuard>,
    status: &Value,
    notify: Notify<'_>,
) -> u32 {
    let workers = worker_versions(status).unwrap_or_default();
    reconcile_workers(cfg, in_flight, &workers, notify).await
}

/// Download skills for each of `workers` (container, version) whose
/// namespace is missing, incomplete, or from another version than the one
/// Compose runs, not overridden locally, and not tried at that version yet.
/// A path:// worker is skipped. Returns how many it downloaded.
async fn reconcile_workers(
    cfg: &SkillsConfig,
    in_flight: &Arc<InFlightGuard>,
    workers: &[(String, String)],
    notify: Notify<'_>,
) -> u32 {
    let global_root = cfg.resolved_skills_folder();
    let local_root = cfg.local_skills_folder();
    let mut reconciled = 0;
    for (name, version) in workers {
        // Compose's version for a path:// worker, which is not from the registry.
        if version == "local" {
            continue;
        }
        // The version keys the attempt and picks the skills: those of the
        // version Compose runs, or the latest tag when it reports none.
        let Some(spec) = reconcile_decision(name, Some(version), &local_root, &global_root)
            .or_else(|| refresh_decision(name, version, &local_root, &global_root))
        else {
            continue;
        };
        if !in_flight.first_try(name, version) {
            continue;
        }
        if reconcile_one(cfg, in_flight, name, &spec, notify).await {
            reconciled += 1;
        }
    }
    reconciled
}

/// Bring the engine's own skill (`iii`) up to date, unless it is overridden
/// locally. The engine is not a worker: it never appears in
/// `compose::status` and no function reports its version, so each boot asks
/// for `latest` and writes it only when its version is new.
async fn refresh_engine_skill(
    cfg: &SkillsConfig,
    in_flight: &Arc<InFlightGuard>,
    notify: Notify<'_>,
) -> bool {
    if cfg.local_skills_folder().join(ENGINE_NAMESPACE).is_dir() {
        return false;
    }
    let latest = VersionSpec::Tag("latest".to_string());
    reconcile_one(cfg, in_flight, ENGINE_NAMESPACE, &latest, notify).await
}

/// Reconcile a single namespace: claim the in-flight slot, download its
/// skills and call the matching `on-change`. Returns `true` iff a bundle was
/// written. Shared by the engine-skill reconcile and the per-worker loop.
async fn reconcile_one(
    cfg: &SkillsConfig,
    in_flight: &Arc<InFlightGuard>,
    name: &str,
    spec: &VersionSpec,
    notify: Notify<'_>,
) -> bool {
    // RAII: _claim drops when this fn returns (or on panic).
    let Some(_claim) = in_flight.claim(name) else {
        return false;
    };
    match download_worker_skills(cfg, name, spec).await {
        Ok(Some(result)) => {
            tracing::info!(worker = name, "auto-download: downloaded skills");
            if let Some((iii, sources)) = notify {
                let source = ClassifiedInput::Registry {
                    worker: name.to_string(),
                    spec: spec.clone(),
                };
                fan_out(iii, sources, &source, &result).await;
            }
            true
        }
        Ok(None) => {
            tracing::debug!(worker = name, "auto-download: nothing to write");
            false
        }
        Err(e) => {
            tracing::warn!(worker = name, error = %e, "auto-download: download failed");
            false
        }
    }
}

/// Fetch the compose project's worker (container) names, retrying with
/// backoff while the engine's worker-manager — which registers
/// `compose::status` — is still coming up. On a cold engine start the
/// worker-manager registers late, so `compose::status` reports
/// `function_not_found` for the first few seconds; without a retry the
/// boot reconcile would skip every worker. `compose::status` replaced
/// `worker::list` in iii 0.23 and is registered in this worker's own
/// namespace, so no namespace override.
///
/// Returns the (container, version) pairs on success, or `None` if
/// `compose::status` never became available within the retry budget (~30s).
async fn fetch_worker_names_with_retry(iii: &IIIClient) -> Option<Vec<(String, String)>> {
    const MAX_ATTEMPTS: u32 = 6;
    for attempt in 1..=MAX_ATTEMPTS {
        let result = iii.call(compose_status_request(10_000)).await;

        match result {
            Ok(val) => {
                return match worker_versions(&val) {
                    Some(workers) => Some(workers),
                    None => {
                        tracing::warn!(
                            "boot reconcile: compose::status returned no `containers` array; skipping worker reconcile"
                        );
                        None
                    }
                };
            }
            Err(e) if attempt == MAX_ATTEMPTS => {
                tracing::warn!(
                    attempt,
                    error = %e,
                    "boot reconcile: compose::status unavailable after retries; skipping worker reconcile"
                );
                return None;
            }
            Err(e) => {
                tracing::debug!(
                    attempt,
                    error = %e,
                    "boot reconcile: compose::status not ready (worker-manager still coming up); retrying"
                );
                tokio::time::sleep(std::time::Duration::from_secs(u64::from(attempt) * 2)).await;
            }
        }
    }
    None
}

/// Spawn a non-blocking boot reconcile task. Always brings the engine's
/// own skill (`iii`) up to date, then fetches the installed worker list and
/// runs the worker pass over it (see [`reconcile_workers`]).
fn spawn_boot_reconcile(
    iii: Arc<IIIClient>,
    cfg: SharedConfig,
    cache: Arc<RegisteredWorkersCache>,
    in_flight: Arc<InFlightGuard>,
    sources: ChangeSources,
) {
    tokio::spawn(async move {
        // Snapshot the live config for this one-shot boot pass. The fields it
        // reads (skills_folder / local_skills_folder) are topology — fixed for
        // the process lifetime — so a snapshot is sufficient.
        let cfg = cfg.load_full();

        // Small delay so the engine has time to wire us up.
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;

        let mut reconciled = 0u32;

        // The engine's own skill comes before the worker list, so it lands
        // even when `compose::status` isn't ready yet on a cold start.
        let notify = Some((iii.as_ref(), &sources));
        if refresh_engine_skill(&cfg, &in_flight, notify).await {
            reconciled += 1;
        }

        // Retry `compose::status` with backoff: the worker-manager that
        // provides it registers late on a cold engine start. The engine
        // skill was already reconciled above, independent of this call.
        let workers = match fetch_worker_names_with_retry(&iii).await {
            Some(w) => w,
            None => {
                if reconciled > 0 {
                    cache.invalidate().await;
                }
                tracing::info!(
                    workers = 0,
                    reconciled,
                    "boot reconcile complete (engine skill only)"
                );
                return;
            }
        };

        reconciled += reconcile_workers(&cfg, &in_flight, &workers, notify).await;

        if reconciled > 0 {
            cache.invalidate().await;
        }

        tracing::info!(
            workers = workers.len(),
            reconciled,
            "boot reconcile complete"
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The `engine::on-workers-changed` event, captured as the `output` of an
    /// Observed envelope: only a connection runs a worker pass.
    #[test]
    fn only_a_worker_connection_runs_a_worker_pass() {
        let change = |event: &str| {
            serde_json::from_value::<WorkersChanged>(json!({
                "observer_id": "obs-1",
                "activation_id": "act-1",
                "function_id": WORKERS_ON_CHANGED_FN,
                "invocation_id": "inv-1",
                "status": "success",
                "started_at_ms": 1,
                "duration_ms": 0.5,
                "output": { "event": event, "worker_id": "w-1" },
            }))
            .unwrap()
        };
        assert!(change("worker_connected").is_connect());
        assert!(!change("worker_disconnected").is_connect());
        assert!(!change("worker_metadata_updated").is_connect());
    }

    /// The observer captures the event (the output) and sets no `deliver`.
    #[test]
    fn worker_connections_are_observed_capturing_output() {
        assert_eq!(
            workers_changed_source(),
            Source::function(WORKERS_ON_CHANGED_FN).capture([Capture::Output])
        );
    }

    /// A connection's worker pass downloads the skills of a worker Compose
    /// added, and asks the registry once per worker version: a worker with
    /// no skills bundle is not asked again on the next connection.
    #[tokio::test]
    async fn the_worker_pass_downloads_new_workers_and_asks_once_per_version() {
        use wiremock::matchers::{method, path, query_param};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        for version in ["1.0.0", "1.1.0"] {
            let bundle = json!({
                "name": "alpha",
                "version": version,
                "skills": [{"path": "index.md", "content": format!("# alpha {version}\n")}],
                "prompts": []
            });
            Mock::given(method("GET"))
                .and(path("/w/alpha/skills"))
                .and(query_param("version", version))
                .respond_with(ResponseTemplate::new(200).set_body_json(&bundle))
                .mount(&server)
                .await;
        }
        Mock::given(method("GET"))
            .and(path("/w/beta/skills"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;
        let tmp = tempfile::tempdir().unwrap();
        let dir = |name: &str| tmp.path().join(name).to_string_lossy().into_owned();
        let cfg = SkillsConfig {
            skills_folder: dir("global"),
            local_skills_folder: dir("local"),
            agents_folder: dir("agents"),
            registry_url: server.uri(),
            ..SkillsConfig::default()
        };
        let in_flight = Arc::new(InFlightGuard::new());
        let status = |alpha: &str, beta: &str| {
            json!({ "containers": [
                { "container": "alpha", "version": alpha, "state": "ready" },
                { "container": "beta", "version": beta, "state": "ready" }
            ]})
        };
        let asked = || async { server.received_requests().await.unwrap().len() };
        let written = cfg.resolved_skills_folder().join("alpha").join("index.md");
        let marked = || {
            iii_directory::functions::download::read_worker_markers(&cfg.resolved_skills_folder())
                .into_iter()
                .find(|m| m.worker == "alpha")
                .and_then(|m| m.version)
        };

        // The first download pulls the skills of the version Compose runs.
        assert_eq!(
            worker_pass(&cfg, &in_flight, &status("1.0.0", "2.0.0"), None).await,
            1
        );
        assert_eq!(
            std::fs::read_to_string(&written).unwrap(),
            "# alpha 1.0.0\n"
        );
        assert_eq!(asked().await, 2);

        // The next connection: alpha is on disk, beta was asked at 2.0.0.
        assert_eq!(
            worker_pass(&cfg, &in_flight, &status("1.0.0", "2.0.0"), None).await,
            0
        );
        assert_eq!(asked().await, 2);

        // Another version of beta is asked again.
        worker_pass(&cfg, &in_flight, &status("1.0.0", "2.1.0"), None).await;
        assert_eq!(asked().await, 3);

        // An updated alpha gets the skills of its new version, once.
        assert_eq!(
            worker_pass(&cfg, &in_flight, &status("1.1.0", "2.1.0"), None).await,
            1
        );
        assert_eq!(
            std::fs::read_to_string(&written).unwrap(),
            "# alpha 1.1.0\n"
        );
        assert_eq!(marked().as_deref(), Some("1.1.0"));
        assert_eq!(asked().await, 4);
        worker_pass(&cfg, &in_flight, &status("1.1.0", "2.1.0"), None).await;
        assert_eq!(asked().await, 4);

        // A path:// worker reports `local`, which is no registry version.
        worker_pass(&cfg, &in_flight, &status("local", "2.1.0"), None).await;
        assert_eq!(asked().await, 4);
    }

    /// The registry is asked for a worker that comes from it, and not for one
    /// that runs from a folder (path://) under the same name.
    #[tokio::test]
    async fn a_worker_run_from_a_folder_takes_nothing_from_the_registry() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let bundle = json!({
            "name": "alpha",
            "version": "1.0.0",
            "skills": [
                {"path": "index.md", "content": "# alpha\n"},
                {"path": "agents/helper.md", "content": "---\nname: Helper\n---\nHelp.\n"},
                {
                    "path": "system-prompts/default.md",
                    "content": "---\ndescription: The default identity.\n---\nYou help.\n"
                }
            ],
        });
        // Whatever version is asked for.
        Mock::given(method("GET"))
            .and(path("/w/alpha/skills"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&bundle))
            .mount(&server)
            .await;
        let tmp = tempfile::tempdir().unwrap();
        let dir = |name: &str| tmp.path().join(name).to_string_lossy().into_owned();
        let cfg = SkillsConfig {
            skills_folder: dir("global"),
            local_skills_folder: dir("local"),
            agents_folder: dir("agents"),
            registry_url: server.uri(),
            ..SkillsConfig::default()
        };
        let in_flight = Arc::new(InFlightGuard::new());
        let status =
            |version: &str| json!({ "containers": [{ "container": "alpha", "version": version }] });
        let skills = cfg.resolved_skills_folder().join("alpha");
        let files = [
            skills.join("index.md"),
            skills.join("system-prompts").join("default.md"),
            cfg.resolved_agents_folder().join("helper.md"),
        ];

        let reconciled = worker_pass(&cfg, &in_flight, &status("local"), None).await;
        assert!(server.received_requests().await.unwrap().is_empty());
        assert_eq!(reconciled, 0);
        for file in &files {
            assert!(!file.exists(), "{} was written", file.display());
        }

        // The same name, installed from the registry, gets all three.
        assert_eq!(
            worker_pass(&cfg, &in_flight, &status("1.0.0"), None).await,
            1
        );
        for file in &files {
            assert!(file.exists(), "{} is missing", file.display());
        }
    }

    /// MOT-5893: the engine's skill was downloaded once and never again, so
    /// a project kept documenting APIs the engine had removed.
    #[tokio::test]
    async fn a_stale_engine_skill_is_replaced_at_boot() {
        use wiremock::matchers::{method, path, query_param};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let bundle = json!({
            "name": "iii",
            "version": "0.26.0",
            "skills": [{"path": "index.md", "content": "call iii.call"}],
        });
        Mock::given(method("GET"))
            .and(path("/w/iii/skills"))
            .and(query_param("version", "latest"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&bundle))
            .mount(&server)
            .await;
        let tmp = tempfile::tempdir().unwrap();
        let dir = |name: &str| tmp.path().join(name).to_string_lossy().into_owned();
        let cfg = SkillsConfig {
            skills_folder: dir("skills"),
            local_skills_folder: dir("skills/iii"),
            agents_folder: dir("agents"),
            registry_url: server.uri(),
            ..SkillsConfig::default()
        };
        let in_flight = Arc::new(InFlightGuard::new());
        let folder = cfg.resolved_skills_folder().join("iii");
        let skill = folder.join("index.md");
        let backups = || {
            std::fs::read_dir(&folder)
                .unwrap()
                .flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "bak"))
                .map(|e| std::fs::read_to_string(e.path()).unwrap())
                .collect::<Vec<_>>()
        };
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&skill, "call iii.trigger").unwrap();
        std::fs::write(
            folder.join(".iii-skill-complete"),
            r#"{"worker":"iii","source":"registry","tag_or_version":"latest","schema":1}"#,
        )
        .unwrap();

        assert!(refresh_engine_skill(&cfg, &in_flight, None).await);
        assert_eq!(std::fs::read_to_string(&skill).unwrap(), "call iii.call");
        assert_eq!(backups(), ["call iii.trigger"]);

        // The next boot, same version: an edit made since stays.
        std::fs::write(&skill, "edited").unwrap();
        assert!(!refresh_engine_skill(&cfg, &in_flight, None).await);
        assert_eq!(std::fs::read_to_string(&skill).unwrap(), "edited");

        // A local override is never asked for.
        let asked = server.received_requests().await.unwrap().len();
        std::fs::create_dir_all(cfg.local_skills_folder().join("iii")).unwrap();
        assert!(!refresh_engine_skill(&cfg, &in_flight, None).await);
        assert_eq!(server.received_requests().await.unwrap().len(), asked);
    }

    /// A worker whose skills an older build downloaded (no version in the
    /// marker) gets those of the version Compose runs.
    #[tokio::test]
    async fn the_worker_pass_replaces_skills_of_an_unknown_version() {
        use wiremock::matchers::{method, path, query_param};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let bundle = json!({
            "name": "alpha",
            "version": "1.0.0",
            "skills": [{"path": "index.md", "content": "current"}],
        });
        Mock::given(method("GET"))
            .and(path("/w/alpha/skills"))
            .and(query_param("version", "1.0.0"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&bundle))
            .mount(&server)
            .await;
        let tmp = tempfile::tempdir().unwrap();
        let dir = |name: &str| tmp.path().join(name).to_string_lossy().into_owned();
        let cfg = SkillsConfig {
            skills_folder: dir("global"),
            local_skills_folder: dir("local"),
            agents_folder: dir("agents"),
            registry_url: server.uri(),
            ..SkillsConfig::default()
        };
        let folder = cfg.resolved_skills_folder().join("alpha");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("index.md"), "stale").unwrap();
        std::fs::write(
            folder.join(".iii-skill-complete"),
            r#"{"worker":"alpha","source":"registry","tag_or_version":"latest","schema":1}"#,
        )
        .unwrap();
        let in_flight = Arc::new(InFlightGuard::new());
        let status = json!({ "containers": [{ "container": "alpha", "version": "1.0.0" }] });
        assert_eq!(worker_pass(&cfg, &in_flight, &status, None).await, 1);
        assert_eq!(
            std::fs::read_to_string(folder.join("index.md")).unwrap(),
            "current"
        );
    }

    #[test]
    fn judge_hub_counts_as_installed_only_by_its_entry_point() {
        let tool = |name: &str| ToolSchema {
            name: name.to_string(),
            description: String::new(),
            parameters: json!({ "type": "object" }),
            namespaces: Vec::new(),
        };
        assert!(!judge_hub_installed(&[], "proj"));
        assert!(!judge_hub_installed(
            &[
                tool("judge-typesafe::evaluate"),
                tool("directory::search_functions"),
            ],
            "proj"
        ));
        assert!(judge_hub_installed(
            &[tool("state::get"), tool("judge::evaluate")],
            "proj"
        ));
        assert!(!judge_hub_installed(
            &[ToolSchema {
                namespaces: vec!["default".into()],
                ..tool("judge::evaluate")
            }],
            "proj"
        ));
        assert!(judge_hub_installed(
            &[ToolSchema {
                namespaces: vec!["proj".into()],
                ..tool("judge::evaluate")
            }],
            "proj"
        ));
        // Never the first namespace that happens to hold it: `alpha` can be another machine.
        assert!(!judge_hub_installed(
            &[ToolSchema {
                namespaces: vec!["alpha".into()],
                ..tool("judge::evaluate")
            }],
            "proj"
        ));
    }
}
