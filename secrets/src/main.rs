//! `secrets` binary.
//!
//! Boot: before any thread exists, turn off SDK payload tracing and take
//! `III_SECRETS_KEY` out of the environment; connect; register the `secrets`
//! configuration entry and read it; open the vault; erase the one-use values
//! whose time ran out, now and from then on; register
//! `secrets::on-changed` and the `secrets::*` functions; follow
//! configuration changes and edits to `.env`; sleep until SIGINT/SIGTERM.
use std::sync::Arc;

use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::prelude::*;

use secrets::access::CallerDirectory;
use secrets::detect::Detector;
use secrets::keys::EnvKey;
use secrets::manager::ManagerToken;
use secrets::{Ctx, Store, StorePaths, configuration};

#[derive(Parser)]
#[command(
    name = "secrets",
    about = "Local protected secret store: secret://NAME references resolved only by allowlisted workers."
)]
struct Cli {
    /// Engine websocket URL.
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
}

/// Logs what `filter` asks for, without the websocket library's own lines,
/// which stay off whatever it says.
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

fn main() -> anyhow::Result<()> {
    // SAFETY: these are the first actions in synchronous main, before this
    // binary constructs its runtime or starts any threads.
    let (env_key, env_token) = unsafe {
        secrets::disable_trace_payloads();
        (EnvKey::take_from_process(), ManagerToken::take_env())
    };
    let cli = Cli::parse();
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    log_subscriber(filter).init();
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run(cli, env_key, env_token))
}

async fn run(cli: Cli, env_key: EnvKey, env_token: Option<String>) -> anyhow::Result<()> {
    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                name: "secrets".into(),
                os: std::env::consts::OS.into(),
                pid: Some(std::process::id()),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    configuration::register(&iii)
        .await
        .map_err(anyhow::Error::msg)?;
    let config = configuration::fetch(&iii)
        .await
        .map_err(anyhow::Error::msg)?;
    let paths = StorePaths::from_config(&config);
    // Beside the key files; without a home directory, beside the vault.
    let manager = ManagerToken::new(
        env_token,
        Some(paths.key_dir.as_deref().unwrap_or(&paths.data_dir)),
    );
    if let Err(error) = manager.current() {
        tracing::error!(error = %error, "no secret can be stored or shared until this is fixed");
    }
    let store = Arc::new(
        Store::new(paths, env_key)
            .with_caller(Arc::new(secrets::backend::EngineCaller(iii.clone()))),
    );
    store.set_backend(config.backend_target()).await;
    let vault_path = store.vault_path().await;
    match store.open().await {
        Ok(count) => tracing::info!(vault = %vault_path.display(), count, "vault open"),
        // Keep serving: every call reports the problem until it is fixed,
        // and the file is never overwritten in the meantime.
        Err(error) => tracing::error!(error = %error, "vault is not usable"),
    }
    // Before any function is there to call.
    store.erase_on_time().await;
    let ctx = Arc::new(Ctx {
        iii: iii.clone(),
        store: store.clone(),
        callers: CallerDirectory::new(iii.clone()),
        manager,
        detector: Detector::from_env(),
        env_watch: Default::default(),
    });
    secrets::register(&ctx);
    secrets::envwatch::follow(&ctx).await;
    configuration::bind_reload(&iii, ctx.clone()).run().await;
    let result = wait_for_shutdown().await;
    ctx.env_watch
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take();
    // shutdown() joins the SDK's connection thread so pending telemetry can
    // flush before main returns.
    tokio::task::spawn_blocking(move || iii.shutdown()).await?;
    result
}

#[cfg(unix)]
async fn wait_for_shutdown() -> anyhow::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    tracing::info!("secrets ready");
    tokio::select! { _ = interrupt.recv() => {}, _ = terminate.recv() => {} }
    tracing::info!("secrets shutting down");
    Ok(())
}

#[cfg(not(unix))]
async fn wait_for_shutdown() -> anyhow::Result<()> {
    tracing::info!("secrets ready");
    tokio::signal::ctrl_c().await?;
    tracing::info!("secrets shutting down");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{EnvFilter, log_subscriber};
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
            assert!(tracing::enabled!(target: "secrets", Level::TRACE));
        });
    }
}
