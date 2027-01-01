use std::pin::pin;
use std::sync::Arc;

use acp_client::agent_path::PathSources;
use acp_client::host::{EngineHost, claim_private_scope};
use acp_client::manager::{Manager, ManagerOptions};
use acp_client::registry::fetch::{Fetch, Public};
use acp_client::registry::shelf::Place;
use acp_client::{configuration, functions};
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{IIIClient, InitOptions, register_worker};
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(
    name = "acp-client",
    about = "ACP client: Agent Client Protocol agent CLIs as Chat harnesses."
)]
struct Cli {
    /// Engine websocket URL.
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let asked = std::env::var(EnvFilter::DEFAULT_ENV).ok();
    let filter = EnvFilter::new(acp_client::logs::directives(asked.as_deref()));
    tracing_subscriber::fmt().with_env_filter(filter).init();
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run(cli))
}

async fn run(cli: Cli) -> anyhow::Result<()> {
    // Installed before boot, so a signal during boot shuts down instead of
    // waiting for boot to end.
    let mut shutdown = pin!(shutdown_signal()?);
    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                name: "acp-client".into(),
                description: Some(
                    "Launches Agent Client Protocol agent CLIs and makes each one a Chat harness."
                        .into(),
                ),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    let engine_url = agent_engine_url(&cli.url);
    if engine_url.is_none() {
        // The URL itself stays out of the log: its secret part is why.
        tracing::warn!(
            "the engine URL has a user name, a password, a path, a query string or a fragment, or is not a URL; agents get no III_URL and no note on calling iii functions"
        );
    }
    let options = ManagerOptions {
        engine_url,
        paths: PathSources::from_env(),
        builtins: acp_client::builtin::BUILTINS,
        registry: registry_place(),
        codex: acp_client::rules::Folders::of_this_user(),
        ..ManagerOptions::default()
    };
    let host = EngineHost::new(iii.clone());
    let manager = Manager::new(host.clone(), options);
    let booted = tokio::select! {
        () = boot(&iii, &host, &manager) => true,
        () = &mut shutdown => false,
    };
    if booted {
        manager.start_rechecks();
        manager.start_updates();
        shutdown.await;
    }
    manager.shutdown().await;
    iii.shutdown_async().await;
    Ok(())
}

/// Without a connection the registry says so when a person opens it.
fn registry_place() -> Place {
    let fetch = Public::new()
        .inspect_err(|error| tracing::warn!(%error, "no agents can be installed"))
        .ok()
        .map(|public| Arc::new(public) as Arc<dyn Fetch>);
    let folder = iii_worker_paths::resolve_path("data/acp-agents");
    Place {
        fetch,
        folder: Some(folder),
        own: acp_client::registry::own::OWN,
        signer: acp_client::registry::signature::signer(),
        fresh: None,
        retry: None,
    }
}

/// The engine URL agents get as `III_URL`. `None` for a URL with userinfo, a
/// path, a query or a fragment, which may hold the worker's credential (and
/// `iii call` refuses a path or a fragment), and for one with no
/// `scheme://host`: then agents get no `III_URL` and no note.
fn agent_engine_url(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    let plain =
        !scheme.is_empty() && !authority.is_empty() && !authority.contains(['/', '@', '?', '#']);
    plain.then(|| url.to_string())
}

async fn boot(iii: &Arc<IIIClient>, host: &Arc<EngineHost>, manager: &Arc<Manager>) {
    if let Err(error) = claim_private_scope(host.as_ref()).await {
        tracing::warn!(%error, "could not claim the chats' options yet; their first use claims them");
    }
    // Interface capture boots with no configuration worker: go on with no agents.
    if let Err(error) = configuration::register_config(iii).await {
        tracing::warn!(%error, "could not register the configuration entry");
    }
    functions::register_static(iii, manager);
    acp_client::ui::register(iii);
    match configuration::fetch_config(iii).await {
        Ok(raw) => manager.apply_config(raw).await,
        Err(error) => tracing::warn!(%error, "could not read the configuration entry; no agents"),
    }
    // After the agents' functions exist: a sweep report lets the harness
    // start the next queued message through `<ns>::harness::turn`.
    manager.boot_sweep().await;
    // An equal map is a no-op, so this pass only catches an edit made since the read.
    configuration::register_config_observer(iii, manager.clone())
        .run()
        .await;
}

#[cfg(unix)]
fn shutdown_signal() -> anyhow::Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    Ok(async move {
        tokio::select! { _ = interrupt.recv() => {}, _ = terminate.recv() => {} }
    })
}

#[cfg(not(unix))]
fn shutdown_signal() -> anyhow::Result<impl Future<Output = ()>> {
    let mut ctrl_c = tokio::signal::windows::ctrl_c()?;
    Ok(async move {
        ctrl_c.recv().await;
    })
}

#[cfg(test)]
mod tests {
    use super::agent_engine_url;

    #[test]
    fn a_plain_engine_url_is_given_to_agents() {
        for url in [
            "ws://127.0.0.1:49134",
            "ws://127.0.0.1:49134/",
            "wss://engine.example",
        ] {
            assert_eq!(agent_engine_url(url).as_deref(), Some(url));
        }
    }

    #[test]
    fn an_engine_url_with_more_than_a_host_or_with_none_is_not() {
        for url in [
            "ws://user:secret@host:49134",
            "ws://token@host:49134/",
            "ws://host:49134?token=secret",
            "ws://host:49134/path?token=secret",
            "wss://engine.example/path",
            "ws://host:49134/secret/",
            "ws://host:49134//",
            "ws://host:49134#secret",
            "",
            "host:49134",
            "ws://",
            "://host",
        ] {
            assert_eq!(agent_engine_url(url), None, "{url}");
        }
    }
}
