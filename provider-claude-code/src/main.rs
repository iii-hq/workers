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
use provider_claude_code::install::Installer;
use provider_claude_code::register::{register_install, register_provider};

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
        /// The gate of a conversation with limits: with no worker to ask, a
        /// shell command asks.
        #[arg(long)]
        limited: bool,
    },
}

/// The harness's configuration from `config.yaml` (nothing at the path is
/// the defaults) and the engine's `url`, or `None` when its block turns it off. A file that cannot
/// be read or parsed turns it off too, never back to the defaults: those
/// would start a harness its block turned off, or run Claude Code from
/// another folder (another login) than the one it names.
#[cfg(unix)]
fn harness_config(path: &str, url: &str) -> Option<cli::config::Config> {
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
    let harness = file.harness.unwrap_or_default();
    match cli::config::Config::from_file(&harness) {
        Ok(Some(mut config)) => {
            if harness.iii_cli != Some(false) {
                config.engine_url = agent_engine_url(url);
                if config.engine_url.is_none() {
                    // This warning does not print the URL: it may hold a credential.
                    tracing::warn!(
                        "the engine URL has a user name, a password, a path, a query string or a fragment, or is not a URL; Claude Code sessions get no III_URL and no note on calling iii functions"
                    );
                }
            }
            Some(config)
        }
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

/// The engine URL sessions get as `III_URL`. `None` for a URL with userinfo,
/// a path, a query or a fragment, which may hold the worker's credential (and
/// `iii call` refuses a path or a fragment), and for one with no
/// `scheme://host`: then sessions get no `III_URL` and no note.
#[cfg(unix)]
fn agent_engine_url(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    let plain =
        !scheme.is_empty() && !authority.is_empty() && !authority.contains(['/', '@', '?', '#']);
    plain.then(|| url.to_string())
}

/// Raises the soft open-file limit, as the ide worker does. A login on Linux
/// usually starts processes with 1024 and one on macOS with 256. Each
/// connection through the stream proxy takes two files, and a worker with none
/// left cannot read its permission rules: Claude Code then asks the person
/// about every call.
#[cfg(unix)]
fn raise_nofile_limit() {
    let mut lim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit and setrlimit only read and write the owned struct.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) } != 0 {
        return;
    }
    let Some(target) = nofile_target(lim.rlim_cur, lim.rlim_max) else {
        return;
    };
    let raised = libc::rlimit {
        rlim_cur: target,
        ..lim
    };
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raised) } == 0 {
        tracing::info!(from = lim.rlim_cur, to = target, "raised open file limit");
    } else {
        tracing::warn!(
            limit = lim.rlim_cur,
            error = %std::io::Error::last_os_error(),
            "could not raise open file limit"
        );
    }
}

/// The soft limit to raise to, or `None` when it is already there. macOS caps at
/// `OPEN_MAX` (10240), the value setrlimit(2) documents as always accepted there.
/// Elsewhere the target stops short of the hard limit, which can be a billion in
/// a container, because some programs loop over every possible descriptor.
#[cfg(unix)]
fn nofile_target(soft: libc::rlim_t, hard: libc::rlim_t) -> Option<libc::rlim_t> {
    let cap = if cfg!(target_os = "macos") {
        10_240
    } else {
        65_536
    };
    let target = hard.min(cap);
    (soft < target).then_some(target)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    if let Some(Command::Hook {
        socket,
        gate,
        limited,
    }) = &cli.command
    {
        // Nothing on stderr either: Claude Code shows a hook's stderr to the person.
        #[cfg(unix)]
        cli::hooks::run_hook_command(socket, *gate, *limited).await;
        #[cfg(not(unix))]
        let _ = (socket, gate, limited);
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
    raise_nofile_limit();

    #[cfg(unix)]
    let harness = harness_config(&cli.config, &cli.url);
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
    register_install(&iii, Installer::from_env());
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
            harness.end_links().await;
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
    use super::{agent_engine_url, harness_config};

    const URL: &str = "ws://127.0.0.1:49134";

    #[test]
    fn nofile_target_raises_soft_toward_the_cap_and_never_lowers() {
        let cap = if cfg!(target_os = "macos") {
            10_240
        } else {
            65_536
        };
        assert_eq!(super::nofile_target(256, libc::RLIM_INFINITY), Some(cap));
        assert_eq!(super::nofile_target(256, 1_024), Some(1_024));
        assert_eq!(super::nofile_target(1_024, 1_024), None);
        assert_eq!(super::nofile_target(1_048_576, libc::RLIM_INFINITY), None);
    }

    #[test]
    fn a_config_that_cannot_be_read_turns_the_harness_off() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let path_str = path.to_str().unwrap();
        // An unknown key next to `enabled: false` does not bring the defaults back.
        std::fs::write(&path, "harness:\n  enabled: false\n  colour: blue\n").unwrap();
        assert!(harness_config(path_str, URL).is_none());
        // Neither does a key that names another folder, when the file is not YAML.
        std::fs::write(
            &path,
            "harness:\n  config_dir: ~/.claude-work\n  stream: [\n",
        )
        .unwrap();
        assert!(harness_config(path_str, URL).is_none());
        // A folder where the file should be cannot be read either.
        assert!(harness_config(dir.path().to_str().unwrap(), URL).is_none());
        // Nor can a symlink whose target is gone.
        let dangling = dir.path().join("dangling.yaml");
        std::os::unix::fs::symlink(dir.path().join("gone.yaml"), &dangling).unwrap();
        assert!(harness_config(dangling.to_str().unwrap(), URL).is_none());
        // No file at all is the defaults; `enabled: false` alone stays off.
        assert!(harness_config(dir.path().join("missing.yaml").to_str().unwrap(), URL).is_some());
        std::fs::write(&path, "harness:\n  enabled: false\n").unwrap();
        assert!(harness_config(path_str, URL).is_none());
    }

    #[test]
    fn sessions_get_the_engine_url_unless_iii_cli_is_off() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let engine_url = |contents: &str, url: &str| {
            std::fs::write(&path, contents).unwrap();
            harness_config(path.to_str().unwrap(), url)
                .unwrap()
                .engine_url
        };
        assert_eq!(engine_url("", URL).as_deref(), Some(URL));
        assert_eq!(
            engine_url("harness:\n  iii_cli: true\n", URL).as_deref(),
            Some(URL)
        );
        assert_eq!(engine_url("harness:\n  iii_cli: false\n", URL), None);
        // The harness still runs, without the address.
        assert_eq!(engine_url("", "ws://user:secret@host:49134"), None);
    }

    #[test]
    fn a_plain_engine_url_is_given_to_sessions() {
        for url in [
            "ws://127.0.0.1:49134",
            "ws://127.0.0.1:49134/",
            "wss://engine.example",
        ] {
            assert_eq!(agent_engine_url(url).as_deref(), Some(url));
        }
    }

    #[test]
    fn an_engine_url_with_more_than_a_host_or_with_none_is_not() {
        for url in [
            "ws://user:secret@host:49134",
            "ws://token@host:49134/",
            "ws://host:49134?token=secret",
            "ws://host:49134/path?token=secret",
            "wss://engine.example/path",
            "ws://host:49134/secret/",
            "ws://host:49134//",
            "ws://host:49134#secret",
            "",
            "host:49134",
            "ws://",
            "://host",
        ] {
            assert_eq!(agent_engine_url(url), None, "{url}");
        }
    }
}
