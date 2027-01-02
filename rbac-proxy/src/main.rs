//! `rbac-proxy` worker entry point.
//!
//! Boot order (binary-worker SOP §4c; spec *Boot order*):
//!   1. parse CLI (`--url` engine seed, `--config` optional one-time seed, `--manifest`,
//!      `--instance`); a bad instance name stops the worker here
//!   2. `register_worker(--url)`               — control connection
//!   3. `register_config(seed)` + `fetch_config()`   — REQUIRED boot dependency (fatal)
//!   4. build `ProxyState`; bind the public listener on `host:port`
//!   5. register `rbac-proxy::status` (`rbac-proxy::<instance>::status`); stop when
//!      the engine refuses it; observe `engine::on-functions-changed` for the
//!      catalog cache
//!   6. (the axum server is spawned by the bind in step 4)
//!   7. `observe_config_changes`               — LAST, so the handler closes over fully-built state
//!   8. wait for SIGINT/SIGTERM → drain → `iii.shutdown_async()`

use std::sync::Arc;

use anyhow::{Context, Result};
use clap::{CommandFactory, FromArgMatches, Parser};
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tokio::sync::RwLock;
use tracing_subscriber::prelude::*;

use rbac_proxy::config::{self, WorkerConfig};
use rbac_proxy::configuration::{self, ConfigCell};
use rbac_proxy::instance::FunctionIds;
use rbac_proxy::server::{ProxyState, ServerHandle};
use rbac_proxy::{claim, functions, manifest};

#[derive(Parser, Debug)]
#[command(
    name = "rbac-proxy",
    about = "RBAC boundary proxy for the iii worker protocol — auth, gating, namespacing, middleware, and engine:: result filtering on its own port."
)]
struct Cli {
    /// iii engine WebSocket URL for the control connection (and the default
    /// upstream for the data plane).
    #[arg(long, env = "III_URL", default_value = config::DEFAULT_ENGINE_URL)]
    url: String,

    /// Optional one-time seed config (YAML) installed as the `configuration`
    /// entry's `initial_value` when none exists yet.
    #[arg(long)]
    config: Option<String>,

    /// Print the publish manifest as JSON and exit (no engine connection).
    #[arg(long)]
    manifest: bool,

    /// Instance name for a proxy that shares its engine with another one:
    /// its functions register as `rbac-proxy::<instance>::status` and so on,
    /// so the engine does not refuse them. It needs a worker name of its own
    /// too (`III_WORKER_NAME`). Lowercase kebab-case. Unset:
    /// `rbac-proxy::status`, as before.
    #[arg(long, env = "RBAC_PROXY_INSTANCE")]
    instance: Option<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let (mut refusals, refusals_layer) = claim::refusals();
    let log_filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_filter(log_filter))
        .with(refusals_layer)
        .init();

    let matches = Cli::command().get_matches();
    let mut cli = Cli::from_arg_matches(&matches)?;
    let from = match matches.value_source("url") {
        Some(clap::parser::ValueSource::CommandLine) => "--url",
        Some(clap::parser::ValueSource::EnvVariable) => "III_URL",
        _ => "default",
    };
    let (url, url_source) = rbac_proxy::start_url(&cli.url, from);
    cli.url = url;

    if cli.manifest {
        let m = manifest::build_manifest();
        println!("{}", serde_json::to_string_pretty(&m).unwrap());
        return Ok(());
    }

    // Refused before anything connects: a bad name never registers anything.
    let ids = FunctionIds::for_instance(cli.instance.as_deref())
        .map_err(anyhow::Error::msg)
        .context("--instance / RBAC_PROXY_INSTANCE")?;
    if ids != FunctionIds::default() {
        tracing::info!(status = %ids.status, "registering this instance's functions under their own ids");
    }

    // 2. Control connection.
    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                name: "rbac-proxy".to_string(),
                os: std::env::consts::OS.to_string(),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));

    // 3. Register schema + fetch authoritative config (REQUIRED).
    let seed = match cli.config.as_deref() {
        Some(path) => match load_seed(path, &cli.url) {
            Ok(c) => {
                tracing::info!(path = %path, "loaded seed config for initial registration");
                Some(c)
            }
            Err(e) => {
                tracing::warn!(path = %path, error = %e, "failed to load seed config; relying on the stored configuration entry");
                None
            }
        },
        None => None,
    };

    configuration::register_config(&iii, seed)
        .await
        .map_err(|e| anyhow::anyhow!(configuration::config_error_summary(&e)))
        .context(
            claim::name_refusal(&iii).unwrap_or("registering rbac-proxy configuration schema"),
        )?;
    let (cfg, configured) = configuration::fetch_config_sourced(&iii, &cli.url)
        .await
        .map_err(|e| anyhow::anyhow!(configuration::config_error_summary(&e)))
        .context(claim::name_refusal(&iii).unwrap_or("loading rbac-proxy configuration"))?;
    if configured && !rbac_proxy::same_upstream(&cfg.engine_url, &cli.url) {
        tracing::warn!(
            "the stored engine_url differs from the URL this worker was started with and wins; \
             if you did not set engine_url yourself, remove it from the configuration to follow the start URL"
        );
    }

    tracing::info!(
        "{}",
        rbac_proxy::upstream_notice(
            &cfg.engine_url,
            if configured { "config" } else { url_source }
        )
    );
    tracing::info!(
        host = %cfg.host,
        port = cfg.port,
        rbac_enabled = cfg.rbac_enabled(),
        auth = ?cfg.rbac.auth_mode(),
        "starting rbac-proxy"
    );
    rbac_proxy::rbac::warn_auth_conflict(&cfg.rbac);
    if let Some(warning) =
        rbac_proxy::endpoints::endpoints_warning(cfg.rbac.expose_endpoints.as_deref())
    {
        tracing::warn!("{warning}");
    }

    // 4. Build state + bind the public listener.
    let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(cfg.clone())));
    let state = ProxyState::new(cell.clone(), iii.clone());
    let server = Arc::new(
        ServerHandle::bind_and_serve(state.clone(), &cfg.host, cfg.port)
            .await
            .context("binding the public RBAC listener")?,
    );

    // 5. Public function + catalog-cache feed.
    functions::register_all(&iii, &state, &ids);
    // Before the others: a proxy that stops never competes for them.
    if let Some(refusal) = refusals.at_startup(&iii).await {
        server.shutdown().await;
        iii.shutdown_async().await;
        anyhow::bail!(refusal);
    }
    functions::register_end_sessions(&iii, &state, &ids);
    configuration::observe_catalog_changes(&iii, state.catalog.clone(), &ids);

    // 7. Config-change observer LAST (closes over the fully-built server handle).
    configuration::observe_config_changes(&iii, cell, server.clone(), cli.url.clone(), &ids);

    tokio::spawn(refusals.watch(iii.clone()));

    tracing::info!("rbac-proxy ready");

    // 8. Drain on signal.
    wait_for_shutdown_signal().await?;
    tracing::info!("rbac-proxy shutting down");
    server.shutdown().await;
    iii.shutdown_async().await;
    Ok(())
}

/// Load a one-time seed config from a YAML file. It is read like a stored
/// entry ([`WorkerConfig::from_json`]), so a seed written for an earlier
/// proxy loads too.
fn load_seed(path: &str, default_engine_url: &str) -> Result<serde_json::Value> {
    let contents = std::fs::read_to_string(path).with_context(|| format!("reading {path}"))?;
    let raw: serde_json::Value =
        serde_yaml_ng::from_str(&contents).with_context(|| format!("parsing {path}"))?;
    let cfg = WorkerConfig::from_json_with(&raw, default_engine_url)
        .map_err(anyhow::Error::msg)
        .with_context(|| format!("parsing {path}"))?;
    // Stored as the seed file wrote it: an `engine_url` it left out stays out.
    Ok(if config::engine_url_is_set(raw.get("engine_url")) {
        cfg.to_json()
    } else {
        cfg.to_seed_json()
    })
}

/// Wait for SIGINT or, on Unix, SIGTERM (so `docker stop` / `kubectl delete`
/// trigger a graceful shutdown, not just Ctrl-C).
async fn wait_for_shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate())?;
        tokio::select! {
            r = tokio::signal::ctrl_c() => r,
            _ = sigterm.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await
    }
}

#[cfg(test)]
mod tests {
    use super::load_seed;

    fn seed_with(yaml: &str) -> serde_json::Value {
        let path = std::env::temp_dir().join(format!(
            "rbac-seed-{}-{}.yaml",
            std::process::id(),
            yaml.len()
        ));
        std::fs::write(&path, yaml).unwrap();
        let v = load_seed(path.to_str().unwrap(), "ws://started-with:1").unwrap();
        std::fs::remove_file(&path).ok();
        v
    }

    #[test]
    fn a_seed_stores_an_engine_url_only_when_the_file_sets_one() {
        assert!(seed_with("port: 1\n").get("engine_url").is_none());
        assert!(
            seed_with("engine_url: \"\"\nport: 2\n")
                .get("engine_url")
                .is_none()
        );
        assert_eq!(
            seed_with("engine_url: wss://own:9\n")["engine_url"],
            "wss://own:9"
        );
    }
}
