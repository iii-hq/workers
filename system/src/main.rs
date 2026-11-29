use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};

use iii_system::config::Config;
use iii_system::platform::Probe;
use iii_system::sampler::{State, now_ms};
use iii_system::streams::{SCAN_EVERY, Scanning};
use iii_system::{boot, manifest};

const ABOUT: &str = "The machine the engine runs on, as an iii worker: CPU, memory, temperature, GPU, disk and network, now and over 24 hours.";

#[derive(Parser, Debug)]
#[command(name = "system", about = ABOUT)]
struct Cli {
    /// The engine passes the worker's `config:` block as `--config <file>`.
    #[arg(long, hide = true)]
    config: Option<String>,
    /// iii engine WebSocket address.
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
    /// Print the registry manifest as JSON and exit without connecting.
    #[arg(long)]
    manifest: bool,
    /// Print one `system::snapshot` (after a second, for the rates) and exit
    /// without connecting.
    #[arg(long, hide = true)]
    sample: bool,
    /// Sample at the observed cadence for this many seconds, building each
    /// sample's event as publishing would, then exit without connecting:
    /// for measuring the sampler's own cost.
    #[arg(long, hide = true, value_name = "SECONDS")]
    soak: Option<u64>,
    /// With `--soak`: scan the processes and containers every 3 seconds as
    /// observed `system::on-processes` and `system::on-containers` do, and
    /// print their last events.
    #[arg(long, hide = true, requires = "soak")]
    streams: bool,
    /// Print what the listing functions return (`system::volumes`,
    /// `system::gpus`, `system::interfaces`, `system::disks`,
    /// `system::sensors`) and exit without connecting.
    #[arg(long, hide = true)]
    options: bool,
}

fn worker_metadata() -> WorkerMetadata {
    WorkerMetadata {
        runtime: "rust".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        name: "system".to_string(),
        os: std::env::consts::OS.to_string(),
        description: Some(ABOUT.to_string()),
        pid: Some(std::process::id()),
        telemetry: None,
        ..WorkerMetadata::default()
    }
}

fn init_logging() {
    let level = std::env::var("RUST_LOG")
        .ok()
        .and_then(|v| v.parse::<tracing::Level>().ok())
        .unwrap_or(tracing::Level::INFO);
    // stderr, so `--manifest` and `--sample` print only their JSON.
    tracing_subscriber::fmt()
        .with_max_level(level)
        .with_writer(std::io::stderr)
        .init();
}

/// `--sample`: two samples a second apart, then the snapshot.
fn sample_once(config: Config) -> Result<()> {
    let mut state = State::new(config, Probe::new());
    state.sample(false, now_ms(), Instant::now());
    std::thread::sleep(Duration::from_secs(1));
    state.sample(false, now_ms(), Instant::now());
    println!("{}", serde_json::to_string_pretty(&state.snapshot(false))?);
    Ok(())
}

/// `--options`: the listing functions' answers.
fn options(config: Config) -> Result<()> {
    let mut state = State::new(config, Probe::new());
    let all = serde_json::json!({
        "volumes": state.volume_options(),
        "gpus": state.gpu_options(),
        "interfaces": state.interface_options(),
        "disks": state.disk_options(),
        "sensors": state.sensor_options(),
    });
    println!("{}", serde_json::to_string_pretty(&all)?);
    Ok(())
}

/// `--soak`: the observed loop's work, without an engine; with `streams`,
/// the process and container scans too.
fn soak(config: Config, secs: u64, streams: bool) -> Result<()> {
    let interval = Duration::from_millis(config.observed_interval_ms);
    let mut state = State::new(config, Probe::new());
    let mut scanning = streams.then(|| Scanning::new(""));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let start = Instant::now();
    let mut samples = 0u64;
    let mut bytes = 0usize;
    let mut scans = 0u64;
    let mut scanned_at: Option<Instant> = None;
    let mut last = (None, None);
    while start.elapsed() < Duration::from_secs(secs) {
        state.sample(true, now_ms(), Instant::now());
        bytes += serde_json::to_value(state.event())?.to_string().len();
        samples += 1;
        if let Some(scanning) = scanning.as_mut()
            && scanned_at.is_none_or(|t| t.elapsed() >= SCAN_EVERY)
        {
            scanned_at = Some(Instant::now());
            scanning.scan([true, false, true], Instant::now());
            let processes = scanning.processes();
            let containers = runtime.block_on(scanning.containers_event());
            bytes += serde_json::to_string(&processes)?.len();
            bytes += serde_json::to_string(&containers)?.len();
            scans += 1;
            last = (Some(processes), Some(containers));
        }
        std::thread::sleep(interval);
    }
    println!("{samples} samples, {scans} scans, {bytes} bytes of events");
    if let (Some(processes), Some(containers)) = last {
        println!("{}", serde_json::to_string_pretty(&processes)?);
        println!("{}", serde_json::to_string_pretty(&containers)?);
    }
    Ok(())
}

fn main() -> Result<()> {
    init_logging();
    let cli = Cli::parse();
    if cli.manifest {
        println!(
            "{}",
            serde_json::to_string_pretty(&manifest::build_manifest())?
        );
        return Ok(());
    }
    let config = cli.config.as_deref().map(Config::load).unwrap_or_default();
    if cli.sample {
        return sample_once(config);
    }
    if cli.options {
        return options(config);
    }
    if let Some(secs) = cli.soak {
        return soak(config, secs, cli.streams);
    }

    // One thread for the sampler and main; the SDK runs its connection,
    // handlers and hooks on a thread of its own.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(run(cli.url, config))
}

async fn wait_for_shutdown_signal() -> Result<()> {
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        result = tokio::signal::ctrl_c() => result?,
        _ = sigterm.recv() => {}
    }
    Ok(())
}

async fn run(url: String, config: Config) -> Result<()> {
    let iii = Arc::new(register_worker(
        &url,
        InitOptions {
            metadata: Some(worker_metadata()),
            ..InitOptions::default()
        },
    ));
    let handle = boot::start(iii.clone(), config, &url);
    tracing::info!("iii-system ready");

    tokio::select! {
        signal = wait_for_shutdown_signal() => {
            signal?;
            tracing::info!("iii-system shutting down");
            handle.shutdown().await;
            iii.shutdown_async().await;
            Ok(())
        }
        err = boot::refused(&iii) => {
            handle.shutdown().await;
            iii.shutdown_async().await;
            Err(anyhow::Error::new(err).context(
                "the engine refused this worker's registration: another system instance \
                 holds this worker name",
            ))
        }
    }
}
