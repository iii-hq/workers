use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use serde::Deserialize;

#[derive(Parser, Debug)]
#[command(name = "control-plane", about = "Local control plane for iii.")]
struct Cli {
    /// The engine passes a worker's `config:` block as `--config <file>`.
    /// Only `data_dir` is read from it; the policies live in the
    /// `control-plane` configuration entry.
    #[arg(long)]
    config: Option<String>,
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
    #[arg(long)]
    manifest: bool,
}

#[derive(Debug, Default, Deserialize)]
struct FileConfig {
    data_dir: Option<String>,
}

fn data_dir(path: Option<&str>) -> PathBuf {
    let from_file = path
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_yaml_ng::from_str::<FileConfig>(&text).ok())
        .unwrap_or_default();
    PathBuf::from(
        from_file
            .data_dir
            .unwrap_or_else(|| iii_control_plane::store::DEFAULT_DATA_DIR.to_string()),
    )
}

fn worker_metadata() -> WorkerMetadata {
    WorkerMetadata {
        runtime: "rust".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        name: "control-plane".to_string(),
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
            serde_json::to_string_pretty(&iii_control_plane::manifest::build_manifest())?
        );
        return Ok(());
    }

    // A restart a moment after the old instance stopped meets its name still
    // held: wait for the engine to let go, with a new connection each time.
    let mut attempt = 0;
    let (iii, _booted) = loop {
        let iii = Arc::new(register_worker(
            &cli.url,
            InitOptions {
                metadata: Some(worker_metadata()),
                ..InitOptions::default()
            },
        ));
        match iii_control_plane::boot::start(iii.clone(), &data_dir(cli.config.as_deref())).await {
            Ok(booted) => break (iii, booted),
            Err(error) if attempt < 60 && iii_control_plane::boot::name_in_use(&error) => {
                attempt += 1;
                tracing::warn!("the previous control-plane still holds the worker name; waiting");
                iii.shutdown_async().await;
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
            Err(error) => return Err(error),
        }
    };
    tracing::info!("control-plane ready");

    tokio::select! {
        signal = tokio::signal::ctrl_c() => {
            signal?;
            tracing::info!("control-plane shutting down");
            iii.shutdown_async().await;
            Ok(())
        }
        error = iii_control_plane::boot::refused(&iii) => {
            iii.shutdown_async().await;
            Err(anyhow::Error::new(error).context(
                "the engine refused this worker's registration: another control-plane instance holds this worker name",
            ))
        }
    }
}
