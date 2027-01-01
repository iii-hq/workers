use std::sync::Arc;

use anyhow::Result;
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};

#[derive(Parser, Debug)]
#[command(
    name = "notifications",
    about = "Tells the person something, on the one device they are at."
)]
struct Cli {
    /// The engine passes a worker's `config:` block as `--config <file>`. This
    /// worker does not read the file.
    #[arg(long, hide = true)]
    config: Option<String>,
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
    /// Keep questions, approvals, failures and usage limits loud when a chat
    /// goes quiet, until you silence them too in the console. Turning off
    /// questions_stay_loud in Settings cannot undo this option.
    #[arg(
        long,
        env = "NOTIFICATIONS_QUESTIONS_STAY_LOUD",
        value_parser = clap::builder::BoolishValueParser::new(),
        num_args = 0..=1,
        require_equals = true,
        default_value = "false",
        default_missing_value = "true"
    )]
    questions_stay_loud: bool,
}

fn worker_metadata() -> WorkerMetadata {
    WorkerMetadata {
        runtime: "rust".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        name: "notifications".to_string(),
        os: std::env::consts::OS.to_string(),
        pid: Some(std::process::id()),
        telemetry: None,
        ..WorkerMetadata::default()
    }
}

/// Turns off the payloads iii-sdk records on every handler's span: the words of
/// a chat are in them, and the engine's trace store would keep them.
///
/// # Safety
/// The entire process must be single-threaded.
unsafe fn disable_trace_payloads() {
    // SAFETY: the caller guarantees the process is single-threaded.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
}

fn main() -> Result<()> {
    // SAFETY: the first thing the process does, before any thread.
    unsafe { disable_trace_payloads() };
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run())
}

async fn run() -> Result<()> {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let cli = Cli::parse();
    if let Some(path) = cli.config.as_deref() {
        tracing::info!(path = %path, "the notifications worker reads no file of settings");
    }

    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(worker_metadata()),
            ..InitOptions::default()
        },
    ));

    // Without one, no switch silences a question.
    if iii_console_token::make().is_none() {
        tracing::warn!("no console token here: questions and approvals stay loud");
    }
    let boot = iii_notifications::boot::start(iii.clone(), cli.questions_stay_loud);
    tracing::info!("notifications ready");

    tokio::select! {
        signal = tokio::signal::ctrl_c() => {
            signal?;
            tracing::info!("notifications shutting down");
            boot.shutdown();
            iii.shutdown_async().await;
            Ok(())
        }
        err = iii_notifications::boot::refused(&iii) => {
            boot.shutdown();
            iii.shutdown_async().await;
            Err(anyhow::Error::new(err).context(
                "the engine refused this worker's registration: another notifications worker is \
                 connected to it",
            ))
        }
    }
}
