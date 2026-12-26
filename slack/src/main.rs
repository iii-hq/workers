use std::sync::Arc;

use anyhow::{Context, Result};
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tokio::sync::RwLock;

use slack::clients::slack as slack_client;
use slack::configuration::{self, ConfigCell};
use slack::deps::Deps;
use slack::functions::{self, bindings};
use slack::{WorkerConfig, ingress};

#[derive(Parser, Debug)]
#[command(
    name = "slack",
    about = "Slack Web API + harness bridge as iii functions."
)]
struct Cli {
    #[arg(long)]
    config: Option<String>,

    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,

    #[arg(long)]
    manifest: bool,

    /// Run a function that has a describer only for a call it described before,
    /// once for each time: for an engine whose approval gate shows these lines.
    /// A flag and not a setting, so that no change of the configuration lifts it.
    /// It goes by the name a worker registers with (`--described-for`), so it is for an
    /// engine where it is settled who may connect as that worker.
    #[arg(long)]
    only_described: bool,

    /// The worker whose descriptions count, by the name the engine gives for it: the
    /// approval gate. Anybody else who has a call described only reads the line. A worker
    /// registers with a name of its choice, so settle who may connect with this one.
    #[arg(long, value_name = "WORKER", default_value = slack::said::GATE)]
    described_for: String,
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
        let m = slack::manifest::build_manifest();
        println!("{}", serde_json::to_string_pretty(&m).unwrap());
        return Ok(());
    }

    let seed = cli.config.as_deref().and_then(|path| match WorkerConfig::from_file(path) {
        Ok(c) => Some(c),
        Err(e) => {
            tracing::warn!(error = %e, path, "failed to parse --config seed; continuing without seed");
            None
        }
    });

    let iii = register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                name: "slack".to_string(),
                os: std::env::consts::OS.to_string(),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    );
    let iii = Arc::new(iii);

    // Only the process, never the configuration, may let a token go to a loopback
    // API root (a local stand-in for Slack).
    if std::env::var(slack::config::ALLOW_LOOPBACK_ENV).as_deref() == Ok("1") {
        slack::config::allow_loopback_api_base(true);
        tracing::warn!(
            "{} is set: loopback API roots are accepted",
            slack::config::ALLOW_LOOPBACK_ENV
        );
    }

    configuration::register_config(&iii, seed.as_ref())
        .await
        .map_err(anyhow::Error::msg)
        .context("registering slack configuration schema")?;
    let cfg = configuration::fetch_config(&iii)
        .await
        .map_err(anyhow::Error::msg)
        .context("loading slack configuration")?;
    cfg.validate()
        .map_err(anyhow::Error::msg)
        .context("invalid slack configuration")?;

    let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(cfg)));
    let deps = Arc::new(Deps::new(iii.clone(), cell.clone()));

    deps.said.described_for(cli.described_for);
    if cli.only_described {
        deps.said.only_described();
    }
    functions::register_all(&iii, &deps);

    // Re-read a `secret://` token as soon as the secrets worker changes it. The
    // observer stays `pending` while the secrets worker is absent.
    slack::secrets::observe_secret_changes(&iii, deps.secrets.clone());

    // Session, harness and approval observers, created at once. Each stays
    // `pending` until its worker registers the function, so an approval-gate
    // that connects later is observed with no extra step.
    bindings::observe_events(&iii);

    configuration::observe_config_changes(&iii, cell.clone(), deps.clone());

    // Best-effort identity check at boot, logged only (it does not block boot if
    // Slack is unreachable): the bot token when there is one, else the user token.
    // The bridge's cached identity is stored by `ingress::apply` below, under its
    // lock, so a reload during this check cannot be overwritten by it.
    let kind = slack_client::choose(cell.read().await.has_bot(), false);
    match slack_client::auth_test_with(&deps, None, kind).await {
        Ok(id) => {
            tracing::info!(team = ?id.team, user = ?id.user_id, token = kind.field(), "slack identity resolved");
        }
        Err(e) => tracing::warn!(error = %e, token = kind.field(), "auth.test failed at boot"),
    }

    // Serve the bridge HTTP routes if the bridge is configured.
    ingress::apply(&deps).await;

    tracing::info!("slack worker ready, waiting for invocations");
    tokio::signal::ctrl_c().await?;
    tracing::info!("slack worker shutting down");
    ingress::shutdown(&deps).await;
    iii.shutdown_async().await;
    Ok(())
}
