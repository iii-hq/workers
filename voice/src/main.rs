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
//! 7. wait for a signal, end every call and close every session so observers
//!    see the end, then shut the SDK down cleanly

use std::io::Write;
use std::sync::Arc;

use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tokio::sync::RwLock;
use tracing_subscriber::EnvFilter;

use voice::call::driver::{self, Calls};
use voice::config::WorkerConfig;
use voice::configuration::ConfigCell;
use voice::engine::{Engine, LoadKey};
use voice::events::{self, Emitter, IiiDeliverer};
use voice::functions::settings::SettingsStore;
use voice::functions::{self, AppState};
use voice::session::Sessions;
use voice::steps::Steps;
use voice::talk::driver::Talks;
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

/// Logs where a panic was, and its message only when it is a literal of the
/// code: any other may quote what was said, as when a text is cut in the wrong
/// place, and no word said goes to a log.
fn keep_words_out_of_panics() {
    std::panic::set_hook(Box::new(|panic| {
        let place = panic.location().map(ToString::to_string);
        let place = place.unwrap_or_default();
        let literal = panic.payload().downcast_ref::<&'static str>();
        let message = literal.unwrap_or(&"(message hidden: it may quote what was said)");
        // Not `eprintln!`: it panics when nobody reads the log any more, and a
        // panic in here ends the worker.
        let _ = writeln!(std::io::stderr(), "voice panicked at {place}: {message}");
    }));
}

fn main() -> anyhow::Result<()> {
    // SAFETY: runs first in main, before the runtime or any other thread.
    unsafe { disable_trace_payloads() };
    keep_words_out_of_panics();
    let cli = Cli::parse();
    #[cfg(voice_accelerator)]
    if cli.sherpa_accelerator_worker {
        return voice::sherpa_accel::serve();
    }
    run(cli)
}

fn seed_from(path: Option<&str>) -> anyhow::Result<Option<WorkerConfig>> {
    path.map(|file| {
        WorkerConfig::from_file(file)
            .map_err(|cause| anyhow::anyhow!("Cannot load --config {file:?}: {cause}"))
    })
    .transpose()
}

#[tokio::main]
async fn run(cli: Cli) -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        // It would panic at each line when neither output can be written.
        .log_internal_errors(false)
        .init();

    if cli.manifest {
        println!(
            "{}",
            serde_json::to_string_pretty(&manifest::build_manifest())?
        );
        return Ok(());
    }

    // Never turn a broken file into a default seed, even on reconnect.
    let (seed, seed_error) = match seed_from(cli.config.as_deref()) {
        Ok(config) => (
            configuration::Seed::Initial(Box::new(config.unwrap_or_default())),
            None,
        ),
        Err(error) => {
            tracing::warn!(%error, "both Voice entries must already be stored");
            (configuration::Seed::StoredOnly, Some(error))
        }
    };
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

    if let Err(cause) = configuration::register_config(&iii, &seed).await {
        let error = anyhow::anyhow!("configuration::register failed: {cause}");
        // The warning can be filtered out. Keep the seed diagnostic on stderr too.
        return Err(match seed_error {
            Some(problem) => error.context(problem),
            None => error,
        });
    }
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
    let calls = Arc::new(Calls::default());
    let talks = Arc::new(Talks::default());
    let speaker = Arc::new(Speaker::new(emitter.clone()));
    let state = Arc::new(AppState {
        iii: iii.clone(),
        cfg: cell.clone(),
        engine: engine.clone(),
        sessions: sessions.clone(),
        calls: calls.clone(),
        talks: talks.clone(),
        speaker: speaker.clone(),
        emitter,
        settings,
        steps: Steps::new(iii.clone()),
        desk: Arc::default(),
    });

    driver::register(&iii, calls.clone());
    voice::talk::driver::register(&iii, talks.clone());
    functions::follow_who_comes_and_leaves(&iii, state.steps.clone(), state.desk.clone());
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

    let sweep = sessions.spawn_sweep();
    let unload = engine.spawn_unload(cell.clone());
    let leftovers = engine.spawn_sweep(cell.clone());

    let options = functions::choices::watch(&iii, &state);
    let look_at_the_yes = |state: Arc<AppState>, begins| async move {
        if let Err(error) = functions::choices::look_at_the_yes(&state, begins).await {
            tracing::warn!(%error, "an old yes to live words is still in the settings");
        }
    };
    look_at_the_yes(state.clone(), true).await;
    let reload_engine = engine.clone();
    let reload_state = state.clone();
    let on_reload: configuration::OnReload = Arc::new(move |deployment_changed| {
        if deployment_changed {
            options.tell();
        }
        let engine = reload_engine.clone();
        let state = reload_state.clone();
        if deployment_changed {
            tokio::spawn(look_at_the_yes(state.clone(), false));
        }
        tokio::spawn(async move {
            if deployment_changed {
                let cfg = state.cfg.read().await;
                let now = LoadKey::from_config(&cfg);
                if engine.live_key().await.is_some_and(|key| key != now) {
                    tracing::info!(
                        "speech model settings changed; the recognizer reloads on next use"
                    );
                    engine.invalidate().await;
                }
            }
            functions::settings::on_reload(&state).await;
        });
    });
    let observer = configuration::observe_config_changes(&iii, cell.clone(), on_reload.clone());
    // An edit between the first read and activation produced no event for us.
    // A pending observer must not block startup or shutdown.
    let catch_up = tokio::spawn(async move {
        if observer.ready().await.is_ok() {
            functions::settings::on_reload(&state).await;
        } else {
            tracing::warn!("configuration observer unavailable; refresh Voice settings manually");
        }
    });
    let returns = tokio::spawn(configuration::register_at_each_return(
        iii.clone(),
        seed,
        cell.clone(),
        on_reload,
    ));

    tracing::info!(url = %cli.url, "voice worker ready");

    wait_for_shutdown().await?;
    sweep.abort();
    unload.abort();
    leftovers.abort();
    catch_up.abort();
    returns.abort();
    tokio::join!(calls.stop_all(), talks.stop_all());
    sessions.stop_all().await;
    speaker.stop(None).await;
    iii.shutdown_async().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};

    use super::*;

    #[test]
    fn only_an_omitted_seed_can_fall_back_to_defaults() {
        assert!(seed_from(None).unwrap().is_none());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("voice.yaml");
        let file = Some(path.to_str().unwrap());
        let missing = seed_from(file).unwrap_err().to_string();
        assert!(
            missing.contains("voice.yaml")
                && missing.contains(&std::io::ErrorKind::NotFound.to_string())
        );
        std::fs::write(&path, "speech: {languages: {en: {speak: hidden_preset}}}").unwrap();
        let error = seed_from(file).unwrap_err().to_string();
        assert!(
            error.contains("--config") && error.contains("voice.yaml") && error.contains("speak")
        );
        assert!(!error.contains("hidden_preset"));
        std::fs::write(&path, "speech: {speed: 1.25}").unwrap();
        assert_eq!(seed_from(file).unwrap().unwrap().speech.speed, 1.25);
    }

    #[test]
    fn yaml_errors_locate_the_problem_without_echoing_keys_or_expanded_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("voice.yaml");
        for (yaml, stage) in [
            (
                "speech: {private_key: '${VOICE_TEST_SEED:private_value}'}",
                "before",
            ),
            ("max_sessions: ${VOICE_TEST_SEED:private_value}", "after"),
            ("tts: [", "after"),
        ] {
            std::fs::write(&path, yaml).unwrap();
            let message = seed_from(path.to_str()).unwrap_err().to_string();
            assert!(message.contains("voice.yaml") && message.contains(stage));
            assert!(
                message.contains("line ") && message.contains("column "),
                "{message}"
            );
            assert!(
                !message.contains("private_key")
                    && !message.contains("private_value")
                    && !message.contains("VOICE_TEST_SEED")
            );
        }
    }

    /// A worker of its own that panics three times, run by the tests below.
    #[test]
    #[ignore = "run by the tests below, as another process"]
    fn panics() {
        keep_words_out_of_panics();
        let said = String::from("the words that were said");
        let _ = std::panic::catch_unwind(|| panic!("a literal of the code"));
        let _ = std::panic::catch_unwind(|| panic!("{said}"));
        let _ = std::panic::catch_unwind(|| said[..usize::MAX].len());
    }

    fn panicking(stderr: impl Into<Stdio>) -> std::process::Output {
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::panics", "--ignored", "--nocapture"])
            .stderr(stderr)
            .output()
            .unwrap()
    }

    #[test]
    fn a_panic_logs_its_place_and_no_words() {
        let log = String::from_utf8(panicking(Stdio::piped()).stderr).unwrap();
        assert_eq!(log.matches("voice panicked at src/main.rs").count(), 3);
        assert!(log.contains("a literal of the code"), "{log}");
        assert!(!log.contains("words that were"), "{log}");
        assert_eq!(log.matches("hidden").count(), 2, "{log}");
    }

    #[test]
    fn a_panic_that_cannot_be_logged_does_not_end_the_worker() {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let ended = panicking(writer);
        assert!(ended.status.success(), "{}", ended.status);
    }
}
