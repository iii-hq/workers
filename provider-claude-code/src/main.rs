//! `provider-claude-code` binary entry.
//!
//! The provider keeps no operator settings of its own: credentials,
//! `api_url`, and `max_tokens` arrive per request from llm-router's resolve
//! step. `config.yaml` holds only the `harness` block, the Chat harness's
//! switches (README § Configuration); any other key is warned about instead
//! of silently dropped. The harness runs on Linux and macOS; elsewhere the
//! worker is the provider alone.

use clap::{Parser, Subcommand};
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
#[cfg(unix)]
use provider_claude_code::cli;
use provider_claude_code::register::register_provider;

#[derive(Parser, Debug)]
#[command(
    name = "provider-claude-code",
    about = "Claude Code for iii: the Anthropic Messages API provider behind llm-router, and the Chat harness that runs the Claude Code CLI itself."
)]
struct Cli {
    /// The worker's configuration: the `harness` block (README § Configuration).
    #[arg(long, default_value = "./config.yaml")]
    config: String,

    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,

    #[arg(long)]
    manifest: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// The hook command Claude Code runs for the harness's sessions
    /// (PreToolUse on AskUserQuestion, and PermissionRequest): hands the
    /// event on stdin to the worker over its local socket and prints the
    /// worker's answer. Prints nothing when the worker is away, so Claude
    /// Code asks in the terminal.
    Hook {
        /// The worker's hook socket.
        #[arg(long)]
        socket: std::path::PathBuf,
        /// The PreToolUse gate every tool call passes (a removed
        /// conversation rule asks again): answers at once or not at all,
        /// never waits for a worker that restarts.
        #[arg(long)]
        gate: bool,
    },
}

/// The harness's configuration from `config.yaml` (nothing at the path is
/// the defaults), or `None` when its block turns it off. A file that cannot
/// be read or parsed turns it off too, never back to the defaults: those
/// would start a harness its block turned off, or run Claude Code from
/// another folder (another login) than the one it names.
#[cfg(unix)]
fn harness_config(path: &str) -> Option<cli::config::Config> {
    let parsed = match std::fs::read_to_string(path) {
        Ok(contents) => cli::config::FileConfig::parse(&contents),
        // A symlink whose target is gone reads as not found too, but it
        // names a file that cannot be read: only an absent path is the
        // defaults.
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                && std::fs::symlink_metadata(path)
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
        {
            Ok(cli::config::FileConfig::default())
        }
        Err(error) => Err(error.into()),
    };
    let file = match parsed {
        Ok(file) => file,
        Err(error) => {
            tracing::warn!(
                path,
                error = format!("{error:#}"),
                "config.yaml unreadable; the Claude Code harness is off"
            );
            return None;
        }
    };
    if !file.other.is_empty() {
        let keys: Vec<&String> = file.other.keys().collect();
        tracing::warn!(
            path,
            ?keys,
            "provider-claude-code reads only the `harness` block of its config; configure the \
             provider via the engine's `llm-router` configuration entry — ignoring these keys"
        );
    }
    match cli::config::Config::from_file(&file.harness.unwrap_or_default()) {
        Ok(Some(config)) => Some(config),
        Ok(None) => {
            tracing::info!("the Claude Code harness is off (harness.enabled: false)");
            None
        }
        Err(error) => {
            tracing::warn!(
                error = format!("{error:#}"),
                "the Claude Code harness is off"
            );
            None
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    if let Some(Command::Hook { socket, gate }) = &cli.command {
        // Nothing on stderr either: Claude Code shows a hook's stderr to the person.
        #[cfg(unix)]
        cli::hooks::run_hook_command(socket, *gate).await;
        #[cfg(not(unix))]
        let _ = (socket, gate);
        return Ok(());
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    // Registry publish pipeline: print the manifest JSON and exit.
    if cli.manifest {
        println!(
            "{}",
            serde_json::to_string_pretty(&provider_claude_code::manifest::build_manifest())?
        );
        return Ok(());
    }

    #[cfg(unix)]
    let harness = harness_config(&cli.config);
    #[cfg(not(unix))]
    if std::fs::read_to_string(&cli.config).is_ok_and(|c| {
        c.lines()
            .map(str::trim)
            .any(|l| !l.is_empty() && !l.starts_with('#') && l != "{}")
    }) {
        tracing::warn!(path = %cli.config, "the Claude Code harness runs only on Linux and macOS; ignoring this file's keys");
    }

    let iii = register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                name: "provider-claude-code".to_string(),
                os: std::env::consts::OS.to_string(),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    );

    // The harness registers its functions before the provider's first await
    // (see cli::worker::start).
    #[cfg(unix)]
    let harness = match harness {
        Some(config) => match cli::worker::start(iii.clone(), config) {
            Ok(worker) => Some(worker),
            Err(error) => {
                tracing::warn!(%error, "the Claude Code harness could not start");
                None
            }
        },
        None => None,
    };

    register_provider(iii.clone()).await?;
    tracing::info!(url = %cli.url, "provider-claude-code registered");

    #[cfg(unix)]
    {
        let mut sigterm =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = sigterm.recv() => {}
        }
        if let Some(harness) = &harness {
            harness.stop();
            // A save still waiting out its delay (a new background session's
            // id, say) would be dropped with the runtime.
            harness.flush_state().await;
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await?;
    iii.shutdown_async().await;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::harness_config;

    #[test]
    fn a_config_that_cannot_be_read_turns_the_harness_off() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let path_str = path.to_str().unwrap();
        // An unknown key next to `enabled: false` does not bring the defaults back.
        std::fs::write(&path, "harness:\n  enabled: false\n  colour: blue\n").unwrap();
        assert!(harness_config(path_str).is_none());
        // Neither does a key that names another folder, when the file is not YAML.
        std::fs::write(
            &path,
            "harness:\n  config_dir: ~/.claude-work\n  stream: [\n",
        )
        .unwrap();
        assert!(harness_config(path_str).is_none());
        // A folder where the file should be cannot be read either.
        assert!(harness_config(dir.path().to_str().unwrap()).is_none());
        // Nor can a symlink whose target is gone.
        let dangling = dir.path().join("dangling.yaml");
        std::os::unix::fs::symlink(dir.path().join("gone.yaml"), &dangling).unwrap();
        assert!(harness_config(dangling.to_str().unwrap()).is_none());
        // No file at all is the defaults; `enabled: false` alone stays off.
        assert!(harness_config(dir.path().join("missing.yaml").to_str().unwrap()).is_some());
        std::fs::write(&path, "harness:\n  enabled: false\n").unwrap();
        assert!(harness_config(path_str).is_none());
    }
}
