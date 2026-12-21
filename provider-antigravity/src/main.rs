//! `provider-antigravity` binary: the worker, and the `mcp-stub` subcommand
//! agy launches for each turn that offers functions.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use clap::{Parser, Subcommand};
use iii_harness_accounts::Accounts;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use provider_antigravity::accounts::{self, ACCOUNTS_PREFIX, AgyAccount};
use provider_antigravity::antigravity::Antigravity;
use provider_antigravity::provider::Provider;
use provider_antigravity::{WORKER_ID, configuration, mcp_stub, ui};
use tokio::signal::unix::{SignalKind, signal};

const DEFAULT_URL: &str = "ws://127.0.0.1:49134";
/// Under compose's 10s stop budget, then SIGKILL of the whole process group.
const SHUTDOWN_WATCHDOG: Duration = Duration::from_millis(8_000);

#[derive(Parser, Debug)]
#[command(
    name = "provider-antigravity",
    about = "The Antigravity CLI (agy acp) as the llm-router provider antigravity."
)]
struct Cli {
    /// Engine URL. Default: III_URL, then III_ENGINE_URL, then ws://127.0.0.1:49134.
    #[arg(long)]
    url: Option<String>,

    /// Accepted for the binary-worker CLI contract; the agy path lives in the configuration entry.
    #[arg(long, hide = true)]
    config: Option<String>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// The stub MCP server agy launches for one turn: declares the functions in TOOLS, runs none.
    #[command(name = "mcp-stub", hide = true)]
    McpStub { tools: PathBuf },
}

fn engine_url(flag: Option<String>) -> String {
    flag.or_else(|| std::env::var("III_URL").ok())
        .or_else(|| std::env::var("III_ENGINE_URL").ok())
        .unwrap_or_else(|| DEFAULT_URL.into())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    if let Some(Command::McpStub { tools }) = cli.command {
        // stdout is the MCP channel here: no logging, no runtime.
        return Ok(mcp_stub::serve(&tools)?);
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run(engine_url(cli.url)))
}

async fn run(url: String) -> Result<(), Box<dyn std::error::Error>> {
    let iii = Arc::new(register_worker(
        &url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                name: WORKER_ID.to_string(),
                os: std::env::consts::OS.to_string(),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;

    let agy_bin = Arc::new(RwLock::new(String::new()));
    let provider = Provider::new((*iii).clone(), Antigravity::new(agy_bin.clone()));
    let registered = Arc::new(AtomicBool::new(false));
    let saved_bin = agy_bin.clone();
    let read_bin = move || {
        saved_bin
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    };
    // Before register(), so the first model listing already uses the saved agy path.
    configuration::watch_config(iii.clone(), {
        let (provider, registered) = (provider.clone(), registered.clone());
        move |value: String| {
            {
                let mut current = agy_bin.write().unwrap_or_else(PoisonError::into_inner);
                if *current == value {
                    return;
                }
                current.clone_from(&value);
            }
            let shown = if value.is_empty() { "auto" } else { &value };
            tracing::info!("provider-antigravity: agy path set to {shown}");
            if registered.load(Ordering::SeqCst) {
                provider.redeclare();
            }
        }
    })
    .await;
    ui::register(&iii);
    let bin_at_register = read_bin();
    provider.register();
    registered.store(true, Ordering::SeqCst);
    // A save that landed before `registered` was set skipped its redeclare: replay it.
    if read_bin() != bin_at_register {
        provider.redeclare();
    }
    let account = Accounts::new(AgyAccount::new(provider.clone()));
    iii_harness_accounts::register(&iii, ACCOUNTS_PREFIX, &account);
    accounts::follow(&account);
    tracing::info!("provider-antigravity connected to {url}");

    tokio::select! {
        _ = terminate.recv() => {}
        _ = interrupt.recv() => {}
    }
    tokio::spawn(async {
        tokio::time::sleep(SHUTDOWN_WATCHDOG).await;
        std::process::exit(1);
    });
    account.harness().close();
    // Together: each may take a few seconds of the watchdog's eight.
    tokio::join!(account.shutdown(), provider.close());
    iii.shutdown_async().await;
    Ok(())
}
