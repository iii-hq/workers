//! The voice worker: speech in, text out, and text back to speech.
//!
//! Boot order, and why:
//!
//! 1. tracing, then the CLI
//! 2. `--manifest` prints and returns without connecting, because the registry
//!    publish pipeline calls it and must not need an engine
//! 3. connect
//! 4. register and fetch the configuration — a required boot dependency
//! 5. register the event functions, then build the engine, sessions and
//!    speaker, then register the functions and the console UI they drive
//! 6. observe configuration updates LAST, so the handler closes over fully
//!    built state; a config change drops the loaded recognizer so the next
//!    call reloads it with the new model or endpointing
//! 7. wait for a signal, close every session so observers see the end,
//!    then shut the SDK down cleanly

use std::sync::Arc;

use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tokio::sync::RwLock;
use tracing_subscriber::EnvFilter;

use voice::config::WorkerConfig;
use voice::configuration::ConfigCell;
use voice::engine::{Engine, LoadKey};
use voice::events::{self, Emitter, IiiDeliverer};
use voice::functions::settings::SettingsStore;
use voice::functions::{self, AppState};
use voice::session::Sessions;
use voice::tts::Speaker;
use voice::{configuration, manifest, ui};

#[derive(Parser, Debug)]
#[command(name = "voice", about = manifest::DESCRIPTION)]
struct Cli {
    /// Optional one-time seed for the configuration entry on first
    /// registration. Never overwrites a stored value.
    #[arg(long)]
    config: Option<String>,

    /// Engine websocket URL.
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,

    /// Print the registry manifest and exit.
    #[arg(long)]
    manifest: bool,

    #[cfg(voice_accelerator)]
    #[arg(long, hide = true)]
    sherpa_accelerator_worker: bool,
}

/// Wait for either interrupt or terminate: a managed worker is stopped with
/// SIGTERM, and a process that only listens for ctrl-c dies without running
/// `shutdown_async`.
#[cfg(unix)]
async fn wait_for_shutdown() -> anyhow::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        result = tokio::signal::ctrl_c() => result?,
        _ = terminate.recv() => {}
    }
    Ok(())
}

#[cfg(not(unix))]
async fn wait_for_shutdown() -> anyhow::Result<()> {
    tokio::signal::ctrl_c().await?;
    Ok(())
}

/// Turns off the payloads iii-sdk records on every handler's span
/// (`iii.invocation.input` and `iii.invocation.output`): they would keep the
/// microphone's sound, the voice that answers and every word said in the
/// engine's trace store. Always, whatever the environment says.
///
/// # Safety
/// The entire process must be single-threaded.
unsafe fn disable_trace_payloads() {
    // SAFETY: the caller guarantees the process is single-threaded.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
}

fn main() -> anyhow::Result<()> {
    // SAFETY: runs first in main, before the runtime or any other thread.
    unsafe { disable_trace_payloads() };
    let cli = Cli::parse();
    #[cfg(voice_accelerator)]
    if cli.sherpa_accelerator_worker {
        return voice::sherpa_accel::serve();
    }
    run(cli)
}

#[tokio::main]
async fn run(cli: Cli) -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    if cli.manifest {
        println!(
            "{}",
            serde_json::to_string_pretty(&manifest::build_manifest())?
        );
        return Ok(());
    }

    let iii = register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                name: "voice".to_string(),
                os: std::env::consts::OS.to_string(),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    );
    let iii = Arc::new(iii);

    let seed = cli
        .config
        .as_deref()
        .and_then(|path| match WorkerConfig::from_file(path) {
            Ok(cfg) => Some(cfg),
            Err(e) => {
                tracing::warn!(error = %e, path, "failed to parse config seed; ignoring it");
                None
            }
        });

    configuration::register_config(&iii, seed.as_ref())
        .await
        .map_err(|e| anyhow::anyhow!("configuration::register failed: {e}"))?;
    let mut cfg = configuration::fetch_config(&iii)
        .await
        .map_err(|e| anyhow::anyhow!("configuration::get failed: {e}"))?;
    cfg.speech = configuration::read_speech(&iii)
        .await
        .map_err(|e| anyhow::anyhow!("speech settings unavailable: {e}"))?;
    tracing::info!(
        stt_backend = ?cfg.stt.backend,
        model = %cfg.stt.model,
        tts_backend = ?cfg.tts.backend,
        models_dir = %cfg.models_path().display(),
        "configuration loaded"
    );
    let settings = Arc::new(SettingsStore::default());
    let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(cfg)));

    events::register(&iii);
    let emitter = Arc::new(Emitter::new(Arc::new(IiiDeliverer::new(iii.clone()))));
    let engine = Engine::new();
    #[cfg(voice_accelerator)]
    let engine = match std::env::current_exe() {
        Ok(exe) => engine.with_accelerator_helper(exe),
        Err(_) => engine,
    };
    let engine = Arc::new(engine);
    let sessions = Arc::new(Sessions::new(
        iii.clone(),
        engine.clone(),
        emitter.clone(),
        cell.clone(),
    ));
    let speaker = Arc::new(Speaker::new(emitter.clone()));
    let state = Arc::new(AppState {
        iii: iii.clone(),
        cfg: cell.clone(),
        engine: engine.clone(),
        sessions: sessions.clone(),
        speaker: speaker.clone(),
        emitter,
        settings,
    });

    functions::register_all(&iii, &state);
    ui::register(&iii);

    // fn held = dictate, as in Wispr Flow; the console decides what to do.
    let runtime = tokio::runtime::Handle::current();
    let hotkey_emitter = state.emitter.clone();
    voice::hotkey::spawn(move |action| {
        let emitter = hotkey_emitter.clone();
        runtime.spawn(async move {
            let event = voice::hotkey::HotkeyEvent {
                key: "fn".into(),
                action,
                timestamp_ms: events::now_ms(),
            };
            emitter.emit(events::EventKind::Hotkey, &event).await;
        });
    });

    sessions
        .set_progress_sink(functions::catalog::progress_sink(&state))
        .await;
    let sweep = sessions.spawn_sweep();

    let reload_engine = engine.clone();
    let reload_state = state.clone();
    configuration::observe_config_changes(
        &iii,
        cell.clone(),
        Arc::new(move |deployment_changed| {
            let engine = reload_engine.clone();
            let state = reload_state.clone();
            tokio::spawn(async move {
                if deployment_changed {
                    // Compare with the current deployment, never a snapshot
                    // captured before another reload. Hold it through eviction.
                    let cfg = state.cfg.read().await;
                    if let Some(loaded) = engine.current().await
                        && loaded.key != LoadKey::from_config(&cfg)
                    {
                        tracing::info!(
                            "speech model settings changed; the recognizer reloads on next use"
                        );
                        engine.invalidate().await;
                    }
                }
                functions::settings::on_reload(&state).await;
            });
        }),
    );

    tracing::info!(url = %cli.url, "voice worker ready");

    wait_for_shutdown().await?;
    sweep.abort();
    sessions.stop_all().await;
    speaker.stop(None).await;
    iii.shutdown_async().await;
    Ok(())
}
