use std::sync::Arc;

use anyhow::{Context, Result};
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::prelude::*;

use tmux::accounts::project::Projects;
use tmux::collector::{Collector, ConsoleClients};
use tmux::config::WorkerConfig;
use tmux::events::{self, Monitor};
use tmux::functions::{self, Ctx, accounts};
use tmux::terminal::{self, TerminalManager};
use tmux::{binary, configuration, install, manifest, ui};

const ABOUT: &str = "tmux as an iii worker: sessions and windows, agent / compose / port status per pane, and a Console page with a live tmux terminal.";

#[derive(Parser, Debug)]
#[command(name = "tmux", about = ABOUT)]
struct Cli {
    /// YAML seed applied only when the `tmux` configuration entry is first created.
    #[arg(long)]
    config: Option<String>,
    /// iii engine WebSocket address.
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
    /// Print the registry manifest as JSON and exit without connecting.
    #[arg(long)]
    manifest: bool,
    /// Install tmux on this machine the way `tmux::install` does and exit,
    /// without connecting. The final status is the last line of stdout.
    #[arg(long)]
    install_tmux: bool,
}

/// What is typed or pasted in a terminal, a sign-in's link and code and an
/// account's token: not even the error texts of these are kept in the traces.
const UNTRACED: [&str; 5] = [
    accounts::CREDENTIAL,
    accounts::LOGIN_START,
    accounts::LOGIN_CODE,
    "tmux::terminal::write",
    "tmux::terminal::upload",
];

async fn wait_for_shutdown_signal() -> Result<()> {
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        result = tokio::signal::ctrl_c() => result?,
        _ = sigterm.recv() => {}
    }
    Ok(())
}

fn load_seed(path: &str) -> Option<WorkerConfig> {
    let contents = std::fs::read_to_string(path)
        .map_err(|error| tracing::warn!(path, %error, "ignoring unreadable seed config"))
        .ok()?;
    let value: serde_json::Value = serde_yaml_ng::from_str(&contents)
        .map_err(|error| tracing::warn!(path, %error, "ignoring invalid seed YAML"))
        .ok()?;
    WorkerConfig::from_json(&value)
        .map_err(|error| tracing::warn!(path, %error, "ignoring invalid seed config"))
        .ok()
}

fn main() -> Result<()> {
    // This binary shares its name with tmux. If tmux resolution ever probes
    // a copy of it, answer like a program that is not tmux and stop there.
    if std::env::var_os(binary::PROBE_ENV).is_some() {
        std::process::exit(2);
    }
    // iii-sdk records each call's input and answer on its span, which would keep
    // what is typed in a terminal, a sign-in's code and an account's token in the
    // engine's traces. Off, whatever the environment says.
    // SAFETY: before the runtime or any other thread.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run())
}

/// Logs what `filter` asks for, without the websocket library's own lines,
/// which stay off whatever it says: they are whole messages, with what is typed
/// in a terminal and what it shows.
fn log_subscriber(filter: EnvFilter) -> impl tracing::Subscriber + Send + Sync {
    let no_websocket = filter_fn(|meta| {
        let library = meta.target().split("::").next();
        !matches!(library, Some("tungstenite" | "tokio_tungstenite"))
    });
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .finish()
        .with(no_websocket)
}

async fn run() -> Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    log_subscriber(filter).init();

    let cli = Cli::parse();
    if cli.manifest {
        println!(
            "{}",
            serde_json::to_string_pretty(&manifest::build_manifest())?
        );
        return Ok(());
    }
    if cli.install_tmux {
        std::process::exit(install::run_cli().await);
    }

    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                name: "tmux".to_string(),
                os: std::env::consts::OS.to_string(),
                description: Some(ABOUT.to_string()),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));

    let seed = cli.config.as_deref().and_then(load_seed);
    configuration::register(&iii, seed.as_ref())
        .await
        .map_err(anyhow::Error::msg)
        .context("registering tmux configuration")?;
    let config = match configuration::fetch(&iii).await {
        Ok(config) => config,
        Err(error) => {
            tracing::error!(%error, "stored tmux configuration unusable; starting with defaults");
            WorkerConfig::default()
        }
    }
    .into_shared();
    // The variable set in `main` leaves the error texts in the traces: those of
    // these functions go too. The engine answered, so the SDK's tracer provider
    // is in place.
    iii_quiet_traces::install(&UNTRACED);
    iii_console_ui::register_configuration_identity(&iii, "tmux", configuration::config_id());

    let console = ConsoleClients::default();
    let collector = Arc::new(Collector::new(config.clone(), console.clone()));
    let monitor = Monitor::new((*iii).clone(), collector.clone());
    let poke = {
        let monitor = monitor.clone();
        Arc::new(move || monitor.poke()) as Arc<dyn Fn() + Send + Sync>
    };
    let engine_observes = {
        let iii = iii.clone();
        Arc::new(move || iii.engine_supports_observe())
            as Arc<dyn Fn() -> Option<bool> + Send + Sync>
    };
    let terminals = TerminalManager::new(
        Arc::new((*iii).clone()),
        collector.clone(),
        console,
        poke,
        engine_observes,
    );
    // Files pasted into a terminal more than a week ago, and the oldest past
    // the budget; each upload sweeps too.
    tokio::task::spawn_blocking(|| {
        let swept = terminal::upload::this_cache_folder()
            .and_then(|cache| terminal::upload::sweep_at_start(&cache));
        match swept {
            Ok(0) => {}
            Ok(removed) => tracing::info!(removed, "old uploads removed"),
            Err(reason) => tracing::warn!(%reason, "uploads not swept"),
        }
    });

    functions::register_all(
        &iii,
        Arc::new(Ctx {
            collector: collector.clone(),
            monitor: monitor.clone(),
            transcripts: Default::default(),
            projects: Projects::of((*iii).clone()),
            codex_homes: tmux::accounts::codex_home::Homes::of((*iii).clone()),
        }),
    );
    terminal::register(&iii, terminals.clone());
    events::register(&iii, monitor.clone());
    let reload = configuration::bind_reload(&iii, config);
    reload.run().await;
    ui::register(&iii);

    monitor.spawn();
    terminals.spawn_reaper();
    {
        let iii = iii.clone();
        tmux::accounts::daemon::spawn(
            collector.clone(),
            monitor.clone(),
            Arc::new(move || iii.is_observed(events::ON_CHANGED_FN)),
        );
        tmux::accounts::daemon::spawn_pending(collector.clone(), monitor.clone());
    }

    let info = collector.info().await;
    match (&info.path, &info.version) {
        (Some(path), Some(version)) => {
            tracing::info!(%path, %version, server_running = info.server_running, "tmux worker ready")
        }
        _ => tracing::warn!(error = ?info.error, "tmux worker ready, but tmux is unavailable"),
    }

    wait_for_shutdown_signal().await?;
    let detached = terminals.close_all().await;
    let logins = collector.accounts().logins.cancel_all();
    if logins > 0 {
        tracing::info!(logins, "sign-ins under way stopped");
    }
    tracing::info!(detached, "tmux worker shutting down");
    iii.shutdown_async().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};
    use tracing::Level;

    use super::{Cli, EnvFilter, log_subscriber};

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
            assert!(tracing::enabled!(target: "tmux", Level::TRACE));
        });
    }

    #[test]
    fn url_accepts_the_release_engine_environment() {
        let command = Cli::command();
        let url = command
            .get_arguments()
            .find(|argument| argument.get_id() == "url")
            .expect("url argument exists");
        assert_eq!(url.get_env(), Some(std::ffi::OsStr::new("III_URL")));
    }

    #[test]
    fn there_is_no_version_flag_that_could_pass_for_tmux() {
        // `tmux -V` is how the real tmux is recognised; this binary must not answer it.
        assert!(Cli::try_parse_from(["tmux", "-V"]).is_err());
    }
}
