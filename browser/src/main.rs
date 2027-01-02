//! `browser` binary entry: connect, register configuration + fetch the
//! authoritative value, register the `browser::on-*` event functions and the
//! `browser::*` functions plus the native `browser::*` parse surface, restore
//! the saved tabs, then sleep until Ctrl+C. Tabs sleep and expire on their
//! own deadline timers (see `session::Sessions`), and scrapling sessions reap
//! themselves when idle (see `scrapling::sessions`): no periodic sweep.

use std::sync::Arc;

use anyhow::{Context, Result};
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};

use browser::config::{BrowserEngine, WorkerConfig};
use browser::events::{self, Emitter};
use browser::session::Sessions;
use browser::{configuration, functions, manifest, scrapling};

#[derive(Parser, Debug)]
#[command(
    name = "browser",
    about = "A browser on the iii bus (browser::*): tabs agents and people share."
)]
struct Cli {
    /// Optional YAML seed used to populate `initial_value` on first registration.
    #[arg(long)]
    config: Option<String>,
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
    #[arg(long)]
    manifest: bool,
    /// The one Chromium that draws documents, by its absolute path. Together
    /// with its checksum it wins over `render_chromium` in the settings, and
    /// nothing changes it while the worker runs.
    #[arg(long, env = "BROWSER_RENDER_CHROMIUM")]
    render_chromium: Option<String>,
    /// The SHA-256 of that program.
    #[arg(long, env = "BROWSER_RENDER_CHROMIUM_SHA256")]
    render_chromium_sha256: Option<String>,
}

/// What is typed in a page, what a page shows, its pictures and a crawl's
/// pages: neither the inputs, the answers nor the errors of these are kept in
/// the traces.
const UNTRACED: [&str; 11] = [
    functions::ACT_ID,
    functions::RUN_ID,
    functions::FIND_IN_PAGE_ID,
    functions::SNAPSHOT_ID,
    functions::ELEMENTS_ID,
    functions::DOM_READ_ID,
    functions::FRAME_ID,
    events::ON_FRAME_EVENT_FN,
    events::ON_PICKED_FN,
    scrapling::crawl_feed::ON_CRAWL_ITEM_FN,
    scrapling::crawl_feed::ITEMS_FUNCTION,
];

/// SIGINT and SIGTERM both shut down cleanly: sessions own Chromium
/// processes and temp profiles, and `kill`/`docker stop`/the worker manager
/// all deliver SIGTERM, so ctrl_c alone would orphan them.
async fn wait_for_shutdown_signal() -> Result<()> {
    #[cfg(unix)]
    {
        let mut sigterm =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {
            r = tokio::signal::ctrl_c() => r?,
            _ = sigterm.recv() => {}
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await?;
        Ok(())
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let rust_log = std::env::var("RUST_LOG").ok();
    tracing_subscriber::fmt()
        .with_env_filter(browser::logging::env_filter(rust_log.as_deref()))
        .init();

    let cli = Cli::parse();
    if cli.manifest {
        println!(
            "{}",
            serde_json::to_string_pretty(&manifest::build_manifest()).unwrap()
        );
        return Ok(());
    }

    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                name: "browser".to_string(),
                os: std::env::consts::OS.to_string(),
                description: Some(
                    "A browser on the iii bus (browser::*): tabs agents and people share."
                        .to_string(),
                ),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));

    // Optional YAML seed → initial_value on first registration.
    let seed = cli.config.as_deref().and_then(|path| {
        let contents = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(path, error = %e, "failed to read seed config; ignoring");
                return None;
            }
        };
        match serde_yaml_ng::from_str::<serde_json::Value>(&contents) {
            Ok(v) => match WorkerConfig::from_json(&v) {
                Ok(cfg) => Some(cfg),
                Err(e) => {
                    tracing::warn!(path, error = %e, "failed to parse seed config; ignoring");
                    None
                }
            },
            Err(e) => {
                tracing::warn!(path, error = %e, "failed to parse YAML seed config; ignoring");
                None
            }
        }
    });

    configuration::pin_at_start(cli.render_chromium, cli.render_chromium_sha256)
        .await
        .map_err(anyhow::Error::msg)?;
    configuration::register_config(&iii, seed.as_ref())
        .await
        .map_err(anyhow::Error::msg)
        .context("registering browser configuration schema")?;
    let cfg = configuration::fetch_config(&iii)
        .await
        .map_err(anyhow::Error::msg)
        .context("loading browser configuration")?;
    let cfg = configuration::held_at_start(cfg);
    // The engine answered, so the SDK's tracer provider is in place.
    iii_quiet_traces::install(&UNTRACED);
    iii_quiet_traces::install(&scrapling::UNOBSERVED);
    let scrapling_startup = cfg.scrapling.startup_snapshot();
    scrapling::adaptive::configure(&scrapling_startup.adaptive_storage_path)
        .map_err(anyhow::Error::msg)
        .context("configuring Scrapling adaptive storage")?;
    scrapling::adaptive::configure_quota(cfg.scrapling.adaptive_quota());
    tracing::info!(
        headless = cfg.headless,
        max_sessions = cfg.max_sessions,
        console_buffer = cfg.console_buffer,
        scrapling_security_mode = ?cfg.scrapling.security_mode,
        scrapling_max_sessions = scrapling_startup.max_sessions,
        scrapling_session_idle_timeout_s = scrapling_startup.session_idle_timeout_s,
        scrapling_adaptive_storage_path = %scrapling_startup.adaptive_storage_path,
        "loaded browser configuration"
    );
    // Say it now, not on the first tab: without a Chromium every session
    // fails until one is installed (browser::chromium::install, or the ADE's
    // setup wizard).
    if cfg.engine == BrowserEngine::Chromium {
        match browser::chromium::resolve_executable(&cfg) {
            Some(found) => {
                // The resolver only checks the execute bit: a wrapper script
                // whose target is gone passes it and fails on the first session.
                let probe = found.path.clone();
                let version = tokio::task::spawn_blocking(move || {
                    functions::doctor::chromium_version(&probe)
                })
                .await
                .ok()
                .flatten();
                match version {
                    Some(version) => tracing::info!(
                        path = %found.path.display(),
                        source = found.source.as_str(),
                        version = %version,
                        "chromium found"
                    ),
                    None => tracing::warn!(
                        path = %found.path.display(),
                        source = found.source.as_str(),
                        "chromium found but `--version` printed nothing; sessions will fail \
                         to start (a wrapper script may exec a missing binary)"
                    ),
                }
            }
            None => tracing::warn!("{}", browser::chromium::missing_error(&cfg)),
        }
    }
    let shared = cfg.into_shared();

    // The event functions the browser::* functions call to emit.
    events::register_event_functions(&iii);
    let emitter = Arc::new(Emitter::for_iii(iii.clone()));

    tokio::spawn(browser::html_render::sweep());
    let left = browser::field::ask::left_folders(&std::env::temp_dir());
    tokio::task::spawn_blocking(move || {
        left.iter()
            .for_each(|dir| drop(std::fs::remove_dir_all(dir)));
    });
    let sessions = Sessions::new(shared.clone(), emitter, iii.clone());
    functions::register_all(&iii, &sessions);

    // Scrapling owns a private HTTP/dynamic/stealthy registry. Its ids never
    // enter or control the interactive browser::sessions::* registry.
    let scrapling_ctx = Arc::new(scrapling::net::Ctx::new(sessions.clone(), iii.clone()));
    scrapling::register_all(&iii, &scrapling_ctx);
    // The guidance hook FUNCTION is registered above (inert without an
    // observer); the observer follows the inject_guidance knob — applied here
    // at boot and re-applied by the config-change handler, so console flips
    // take effect without a restart.
    let guidance = scrapling::GuidanceState::default();
    scrapling::apply_guidance(&iii, &guidance, shared.load().scrapling.inject_guidance);

    // A reload may change `inactive_after_ms`: the tabs' idle timers re-arm.
    let rearm = sessions.clone();
    configuration::observe_config_changes(
        &iii,
        shared.clone(),
        guidance,
        Arc::new(move || rearm.config_changed()),
    );

    // Injectable console UI — after the browser::* functions so the console
    // can attribute the assets.
    browser::ui::register(&iii);
    // Native app for the iii app (browser::native-ui); the handle lives as long as the worker.
    let _native_ui = browser::native_ui::register(&iii);

    tracing::info!(
        "browser ready: browser::* sessions + console capture + pick, browser::* parsing"
    );
    wait_for_shutdown_signal().await?;
    tracing::info!("browser shutting down");
    scrapling_ctx.http.close_all().await;
    sessions.stop_all().await;
    iii.shutdown_async().await;
    Ok(())
}
