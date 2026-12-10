use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};

use eval::store::App;
use eval::{fix, functions, ingest, ui};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let url = std::env::var("III_URL").unwrap_or_else(|_| "ws://127.0.0.1:49134".into());
    let dir = std::env::var_os("EVAL_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join(".local/share/iii/eval")
        });
    let gh_bin = std::env::var("EVAL_GH_BIN").unwrap_or_else(|_| "gh".into());
    let poll = std::env::var("EVAL_POLL_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let app = App::open(dir, gh_bin, Duration::from_secs(poll))?;

    let iii = Arc::new(register_worker(
        &url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                name: "eval".into(),
                os: std::env::consts::OS.into(),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    functions::register_all(&iii, &app);
    ui::register(&iii);
    match ingest::remeasure(&app) {
        Ok(0) => {}
        Ok(n) => tracing::info!(cases = n, "re-measured stored cases"),
        Err(e) => tracing::warn!(error = %e, "re-measure failed"),
    }
    fix::recover(&app);
    eval::spec::recover(&app);
    ingest::spawn_loop(app.clone());

    tracing::info!(data_dir = %app.dir.display(), "eval ready");
    tokio::signal::ctrl_c().await?;
    iii.shutdown_async().await;
    Ok(())
}
