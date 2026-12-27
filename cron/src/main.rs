use std::sync::Arc;

use anyhow::Result;
use clap::Parser;
use iii_cron::targets::SavedTargets;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};

#[derive(Parser, Debug)]
#[command(name = "cron", about = "Cron scheduler worker for iii.")]
struct Cli {
    /// Engines before 0.26 passed a worker's `config:` block as `--config
    /// <file>`. The cron worker does not read it.
    #[arg(long, hide = true)]
    config: Option<String>,
    /// What a saved schedule may start. Another value is an error: a limit with
    /// a typing mistake must not count as none.
    #[arg(long, env = "III_CRON_SAVED_TARGETS", value_enum, default_value_t)]
    saved_targets: SavedTargets,
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
    #[arg(long)]
    manifest: bool,
}

fn worker_metadata() -> WorkerMetadata {
    WorkerMetadata {
        runtime: "rust".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        name: "cron".to_string(),
        os: std::env::consts::OS.to_string(),
        pid: Some(std::process::id()),
        telemetry: None,
        ..WorkerMetadata::default()
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let cli = Cli::parse();
    if cli.manifest {
        println!(
            "{}",
            serde_json::to_string_pretty(&iii_cron::manifest::build_manifest()).unwrap()
        );
        return Ok(());
    }
    if let Some(path) = cli.config.as_deref() {
        tracing::info!(path = %path, "the cron worker does not read --config");
    }
    tracing::info!(saved_targets = ?cli.saved_targets, "what saved schedules may start");

    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(worker_metadata()),
            ..InitOptions::default()
        },
    ));

    let boot = iii_cron::boot::start_with(iii.clone(), cli.saved_targets);
    tracing::info!("iii-cron ready");

    tokio::select! {
        signal = tokio::signal::ctrl_c() => {
            signal?;
            tracing::info!("iii-cron shutting down");
            boot.shutdown().await;
            iii.shutdown_async().await;
            Ok(())
        }
        err = iii_cron::boot::refused(&iii) => {
            boot.shutdown().await;
            iii.shutdown_async().await;
            Err(anyhow::Error::new(err).context(
                "the engine refused this worker's registration: another cron instance \
                 holds this worker name",
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(args: &[&str]) -> Option<SavedTargets> {
        let args = std::iter::once(&"cron").chain(args);
        Some(Cli::try_parse_from(args).ok()?.saved_targets)
    }

    /// Prevents: a limit that is not there, because it was mistyped.
    #[test]
    fn what_it_does_not_know_is_an_error() {
        assert_eq!(read(&[]), Some(SavedTargets::Any));
        assert_eq!(read(&["--saved-targets", "any"]), Some(SavedTargets::Any));
        let limited = read(&["--saved-targets", "agents"]);
        assert_eq!(limited, Some(SavedTargets::Agents));
        for wrong in ["agent", "", "Agents ", "none"] {
            assert_eq!(read(&["--saved-targets", wrong]), None, "{wrong:?}");
        }
        assert_eq!(read(&["--saved-target", "agents"]), None);
    }
}
