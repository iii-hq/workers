//! `ade` worker entry point.
//!
//! Boot sequence:
//!   1. Parse CLI / load the optional YAML seed (with fallback to defaults).
//!   2. Connect to the iii engine over WebSocket via the SDK.
//!   3. Register the Console configuration schema and fetch its authoritative
//!      `http_port` and `data_dir` (falling back to the local seed if
//!      unavailable); point the workspace store at `<data_dir>/workspace.json`
//!      and move a legacy `workspace` section out of the configuration entry.
//!   4. Register `ade::status` and the `ade::workspace::*` functions.
//!   5. Bind the HTTP server on `http_port` and serve `/`, `/assets/*`,
//!      and `/ws` (WebSocket proxy back to the engine).
//!   6. Subscribe to configuration changes so port edits rebind live.
//!   7. Wait for SIGINT or SIGTERM, then signal a graceful HTTP
//!      shutdown and `iii.shutdown_async()`.

use std::sync::Arc;

use anyhow::Result;
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::prelude::*;

use ade::config::redact_url;
use ade::workspace_store::WorkspaceStore;
use ade::{config, configuration, functions, manifest, server, ui, ui_assets};

#[derive(Parser, Debug)]
#[command(
    name = "ade",
    about = "Web console for iii — bundles the React UI and proxies the engine WebSocket on a single port."
)]
struct Cli {
    /// Path to the YAML seed used on first configuration registration.
    #[arg(long, default_value = "./config.yaml")]
    config: String,

    /// iii engine WebSocket URL.
    #[arg(long, env = "III_URL", default_value = config::DEFAULT_ENGINE_URL)]
    url: String,

    /// TCP port seed for `/`, `/assets/*`, and `/ws`. Overrides `http_port`
    /// from the seed file; an existing configuration-worker value still wins.
    #[arg(long)]
    http_port: Option<u16>,

    /// Interface to bind (`127.0.0.1` by default; `0.0.0.0` exposes the ADE worker
    /// and its engine WebSocket proxy on all IPv4 interfaces). Overrides
    /// `http_host` from the seed file. Boot-time only: it does not hot-reload.
    #[arg(long)]
    http_host: Option<String>,

    /// Print the publish manifest as JSON and exit. Used by the
    /// registry publish pipeline; no engine connection.
    #[arg(long)]
    manifest: bool,
}

/// Logs what `filter` asks for, without the websocket library's own lines, and
/// without the SDK's lines that print the whole engine address on every
/// connect: one has it as a field, the telemetry connection's debug line has it
/// in the message. All of these stay off whatever it says.
fn log_subscriber(filter: EnvFilter) -> impl tracing::Subscriber + Send + Sync {
    let no_address_or_websocket = filter_fn(|meta| {
        let library = meta.target().split("::").next();
        !matches!(library, Some("tungstenite" | "tokio_tungstenite"))
            && !(meta.target().starts_with("iii_sdk") && meta.fields().field("address").is_some())
            && !(meta.target() == "iii_helpers::observability::telemetry::connection"
                && *meta.level() >= tracing::Level::DEBUG)
    });
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .finish()
        .with(no_address_or_websocket)
}

#[tokio::main]
async fn main() -> Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    log_subscriber(filter).init();

    let cli = Cli::parse();

    if cli.manifest {
        let m = manifest::build_manifest();
        println!("{}", serde_json::to_string_pretty(&m).unwrap());
        return Ok(());
    }

    let mut cfg = match config::load_config(&cli.config) {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(
                error = %e,
                path = %cli.config,
                "failed to load config, using defaults"
            );
            config::ConsoleConfig::default()
        }
    };
    if let Some(port) = cli.http_port {
        cfg.http_port = port;
    }
    let host_from_cli = cli.http_host.is_some();
    if let Some(host) = cli.http_host {
        cfg.http_host = host;
    }
    let seed_host: std::net::IpAddr = cfg.http_host.trim().parse().map_err(|error| {
        anyhow::anyhow!(
            "http_host {:?} is not an IP address ({error}); use 127.0.0.1, 0.0.0.0 or an interface address",
            cfg.http_host
        )
    })?;

    let seed_origins = cfg
        .allowed_origins
        .iter()
        .map(|origin| config::normalize_origin(origin))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| anyhow::anyhow!(error))?;

    let engine_url = cli.url;

    let iii = register_worker(
        &engine_url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                name: "ade".to_string(),
                os: std::env::consts::OS.to_string(),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    );
    let iii = Arc::new(iii);

    // Match the HTTP worker's configuration lifecycle: local config is only a
    // first-registration seed/fallback; a stored value is authoritative and is
    // fetched before binding the listener.
    if let Err(error) =
        configuration::register_console_config(&iii, cfg.http_port, &cfg.data_dir).await
    {
        tracing::warn!(
            %error,
            "console configuration registration failed; continuing with the local seed"
        );
    } else if let Err(error) = configuration::register_date_time(&iii).await {
        tracing::warn!(%error, "date and time preferences unavailable; using view defaults");
    }
    let runtime_config =
        match configuration::fetch_runtime_config(&iii, cfg.http_port, &cfg.data_dir).await {
            Ok(config) => config,
            Err(error) => {
                tracing::warn!(
                    %error,
                    "console configuration fetch failed; continuing with the local seed"
                );
                configuration::RuntimeConfig::fallback(cfg.http_port, &cfg.data_dir)
            }
        };
    cfg.http_port = runtime_config.http_port;
    cfg.data_dir = runtime_config.data_dir.clone();
    // The interface is a boot-time decision: `--http-host` wins, then the
    // stored `http_host` (compose's `config_override` lands there), then the
    // local seed (`127.0.0.1` unless the seed file says otherwise).
    let bind_host = bind_host_for(host_from_cli, seed_host, runtime_config.http_host);
    server::set_bind_host(bind_host);
    // The stored list wins, then the local seed; a change applies live.
    server::set_seed_allowed_origins(seed_origins.clone());
    let allowed_origins = runtime_config
        .allowed_origins
        .clone()
        .unwrap_or(seed_origins);
    server::set_allowed_origins(allowed_origins.clone());
    server::set_seed_port_up_to(cfg.http_port_up_to);
    server::set_port_up_to(
        runtime_config
            .http_port_up_to
            .unwrap_or(cfg.http_port_up_to),
    );

    // Ephemeral per-instance state (the workspace tabs/panes layout) lives
    // under `data_dir`, never in the committed configuration YAML. Entries
    // written by older ADE versions still carry it: move it over once.
    let workspace = Arc::new(WorkspaceStore::new(runtime_config.resolved_data_dir()));
    if let Err(error) = configuration::migrate_legacy_workspace(&iii, &workspace).await {
        tracing::warn!(
            %error,
            "legacy workspace migration failed; the configuration entry keeps its `workspace` section"
        );
    }

    tracing::info!(
        http_host = %bind_host,
        http_port = cfg.http_port,
        allowed_origins = ?allowed_origins,
        data_dir = %workspace.dir().await.display(),
        engine_url = %redact_url(&engine_url),
        "starting ade worker"
    );

    let cfg = Arc::new(cfg);
    let port = configuration::new_port_cell(cfg.http_port);

    // The ade::ui::* functions register with their observer hooks
    // before the console's own UI observes them. `None` = injectable UI
    // disabled via config.
    let (ui, ui_control) = if cfg.injectable_ui {
        let (registry, control) = ui_assets::start(&iii);
        (Some(registry), Some(control))
    } else {
        tracing::info!("injectable_ui disabled — skipping the ade::ui::* functions and /ui routes");
        (None, None)
    };

    // ade::status is agent-callable: never hand out URL credentials.
    let engine_url_redacted = redact_url(&engine_url);
    functions::register_all(
        &iii,
        port.clone(),
        &engine_url_redacted,
        ui.clone(),
        workspace.clone(),
    );

    // The ADE worker's own injected UI — live port + injectable-UI controls for
    // the `console` configuration entry. Same mechanism as any worker's.
    if cfg.injectable_ui {
        ui::register(&iii);
    }

    configuration::apply_runtime_ui(&runtime_config, ui_control.as_ref()).await;

    if !ade::assets::has_bundle() {
        tracing::warn!(
            "embedded SPA bundle is empty — `/` and `/assets/*` will return 404. \
             Run `pnpm install && pnpm build` in `web/` and rebuild."
        );
    }

    let state = server::AppState::new(Arc::new(engine_url), iii.namespace(), ui, Some(iii.clone()))
        .with_cloud(ade::cloud::Cloud::from_env());
    let server_handle = server::start(cfg.http_port, state.clone()).await?;
    let apply_lock: configuration::ApplyLock = Arc::new(tokio::sync::Mutex::new(()));

    configuration::register_config_observer(
        &iii,
        port.clone(),
        state.clone(),
        server_handle.control.clone(),
        ui_control.clone(),
        workspace.clone(),
        apply_lock.clone(),
    );
    // Close the fetch→observe race: an edit that landed while the server was
    // binding, or before the observer became active, is reconciled through
    // the same serialized apply path.
    configuration::apply_current_config(
        &iii,
        &port,
        &state,
        &server_handle.control,
        ui_control.as_ref(),
        &workspace,
        &apply_lock,
    )
    .await;

    let ready_addr = server_handle
        .current_addr()
        .await
        .unwrap_or(server_handle.local_addr);

    // Print the address actually bound: a `0.0.0.0` listener is reachable
    // from other hosts, and a reader tailing this log deserves to know.
    tracing::info!(
        "ade ready — UI on http://{}/, /ws proxies to {}",
        ready_addr,
        engine_url_redacted,
    );
    // `[stdout]` asks iii compose to surface this line on the CLI.
    println!("[stdout] {}", ready_message(ready_addr));

    wait_for_shutdown_signal().await?;
    tracing::info!("ade shutting down");

    // Serialize shutdown with any in-flight rebind. `rebind` also refuses to
    // install a replacement after the control slot becomes `None`.
    let _apply_guard = apply_lock.lock().await;
    server_handle.shutdown().await;
    iii.shutdown_async().await;
    Ok(())
}

/// Wait for SIGINT or, on Unix, SIGTERM. `tokio::signal::ctrl_c()`
/// alone only catches SIGINT, leaving Docker `docker stop` / k8s
/// `kubectl delete` (which send SIGTERM) to bypass shutdown entirely.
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

/// The operator-facing ready line. An unspecified bind is shown as the
/// loopback of the same family (`127.0.0.1` or `[::1]`) so the URL can be
/// opened as printed.
fn ready_message(addr: std::net::SocketAddr) -> String {
    format!(
        "The ADE is running, open {}/ to use it.",
        ade::functions::status::local_url(addr)
    )
}

/// The interface to bind: an explicit `--http-host` first, then the stored
/// configuration value, then the local seed.
fn bind_host_for(
    host_from_cli: bool,
    seed_host: std::net::IpAddr,
    stored: Option<std::net::IpAddr>,
) -> std::net::IpAddr {
    if host_from_cli {
        return seed_host;
    }
    stored.unwrap_or(seed_host)
}

#[cfg(test)]
mod tests {
    use super::{EnvFilter, bind_host_for, log_subscriber};
    use tracing::Level;

    #[test]
    fn the_websocket_librarys_lines_stay_off() {
        let filter = EnvFilter::new(
            "trace,tungstenite=trace,tungstenite::protocol=trace,tokio_tungstenite=trace",
        );
        tracing::subscriber::with_default(log_subscriber(filter), || {
            assert!(!tracing::enabled!(target: "tungstenite", Level::ERROR));
            assert!(!tracing::enabled!(target: "tungstenite::protocol", Level::TRACE));
            assert!(!tracing::enabled!(target: "tungstenite::protocol::frame", Level::TRACE));
            assert!(!tracing::enabled!(target: "tokio_tungstenite", Level::DEBUG));
            assert!(tracing::enabled!(target: "ade", Level::TRACE));
        });
    }

    #[test]
    fn the_sdks_address_lines_stay_off() {
        for filter in ["info", "trace"] {
            tracing::subscriber::with_default(log_subscriber(EnvFilter::new(filter)), || {
                assert!(!tracing::enabled!(target: "iii_sdk::iii", Level::INFO, address));
                assert!(tracing::enabled!(target: "iii_sdk::iii", Level::WARN));
                assert!(
                    !tracing::enabled!(target: "iii_helpers::observability::telemetry::connection", Level::DEBUG)
                );
                assert!(
                    tracing::enabled!(target: "iii_helpers::observability::telemetry::connection", Level::INFO)
                );
                assert!(!tracing::enabled!(target: "tungstenite::handshake::client", Level::TRACE));
                assert!(tracing::enabled!(target: "ade", Level::INFO));
            });
        }
    }

    #[test]
    fn ready_message_keeps_the_address_family() {
        let v4: std::net::SocketAddr = "0.0.0.0:3113".parse().unwrap();
        let v6: std::net::SocketAddr = "[::]:3113".parse().unwrap();
        assert_eq!(
            super::ready_message(v4),
            "The ADE is running, open http://127.0.0.1:3113/ to use it."
        );
        assert_eq!(
            super::ready_message(v6),
            "The ADE is running, open http://[::1]:3113/ to use it."
        );
    }

    #[test]
    fn bind_host_prefers_cli_then_stored_then_seed() {
        let any = std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);
        let local = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
        assert_eq!(bind_host_for(false, any, None), any);
        assert_eq!(bind_host_for(false, any, Some(local)), local);
        assert_eq!(bind_host_for(true, any, Some(local)), any);
        assert_eq!(bind_host_for(false, local, Some(any)), any);
        assert_eq!(bind_host_for(true, local, Some(any)), local);
    }

    #[tokio::test]
    async fn default_listener_is_loopback_only() {
        let cfg = ade::config::ConsoleConfig::default();
        let host = bind_host_for(false, cfg.http_host.parse().unwrap(), None);
        ade::server::set_bind_host(host);
        let listener = ade::server::bind_listener(0).await.unwrap();

        assert!(
            listener.local_addr().unwrap().ip().is_loopback(),
            "the default ADE listener must not bind every interface"
        );
    }
}
