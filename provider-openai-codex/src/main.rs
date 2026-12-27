//! `provider-openai-codex` binary entry.
//!
//! `api_url` and `max_tokens` settings arrive from the router. The provider
//! manages its OAuth session in the encrypted secrets vault.
//! `--config` is still accepted per the binary-worker CLI contract (the
//! engine passes it when an operator sets a config block); keys found there
//! are warned about instead of silently dropped.

use std::time::Duration;

use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use provider_openai_codex::register::register_provider_and_accounts;

#[derive(Parser, Debug)]
#[command(
    name = "provider-openai-codex",
    about = "OpenAI Codex (ChatGPT subscription) Responses provider worker behind llm-router."
)]
struct Cli {
    /// Accepted for the standard worker CLI contract; provider config comes
    /// from llm-router's resolve step, not from a file.
    #[arg(long, default_value = "./config.yaml")]
    config: String,

    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,

    #[arg(long)]
    manifest: bool,
}

/// True when the YAML contents carry anything beyond comments, blank lines,
/// or a bare empty mapping (`{}`).
fn has_config_keys(contents: &str) -> bool {
    contents
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .any(|line| line != "{}")
}

/// How long the worker has to stop: a CLI that signs somebody in gets a moment
/// to go, and one that renews a sign-in 18 s (`accounts::LAST_ON_STOP`), after
/// which it is left to finish.
const STOP_WITHIN: Duration = Duration::from_secs(30);

/// Ctrl-C, or SIGTERM: how a worker is stopped by whoever runs it.
struct Signals {
    #[cfg(unix)]
    term: tokio::signal::unix::Signal,
    #[cfg(unix)]
    int: tokio::signal::unix::Signal,
}

impl Signals {
    fn new() -> std::io::Result<Self> {
        #[cfg(unix)]
        use tokio::signal::unix::{SignalKind, signal};
        Ok(Self {
            #[cfg(unix)]
            term: signal(SignalKind::terminate())?,
            #[cfg(unix)]
            int: signal(SignalKind::interrupt())?,
        })
    }

    /// The next one.
    async fn next(&mut self) {
        #[cfg(unix)]
        tokio::select! {
            _ = self.term.recv() => {}
            _ = self.int.recv() => {}
        }
        #[cfg(not(unix))]
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// Whether `stopping` came to its end, within `cap` and before anybody asked
/// `again`.
async fn stops(stopping: impl Future<Output = ()>, again: impl Future, cap: Duration) -> bool {
    tokio::select! {
        () = stopping => true,
        _ = again => false,
        () = tokio::time::sleep(cap) => false,
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();

    // Registry publish pipeline: print the manifest JSON and exit.
    if cli.manifest {
        println!(
            "{}",
            serde_json::to_string_pretty(&provider_openai_codex::manifest::build_manifest())?
        );
        return Ok(());
    }

    if let Ok(contents) = std::fs::read_to_string(&cli.config)
        && has_config_keys(&contents)
    {
        tracing::warn!(
            path = %cli.config,
            "provider-openai-codex takes no file-based config; credentials come from the \
             provider session (sign in with ChatGPT in the console) — ignoring this file's keys"
        );
    }

    let iii = register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                name: "provider-openai-codex".to_string(),
                os: std::env::consts::OS.to_string(),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    );

    let accounts = register_provider_and_accounts(iii.clone()).await?;
    #[cfg(feature = "console-ui")]
    provider_openai_codex::ui::register(&iii);
    tracing::info!(url = %cli.url, "provider-openai-codex registered");

    let mut signals = Signals::new()?;
    signals.next().await;
    let stopping = async {
        // First the sign-ins under way, with their CLIs.
        accounts.shutdown().await;
        iii.shutdown_async().await;
    };
    if !stops(stopping, signals.next(), STOP_WITHIN).await {
        tracing::warn!("provider-openai-codex stopped before everything of it had");
        // A Codex that still renews a sign-in is left alone, on purpose: it was
        // told to go by the end of its input, on which it writes what OpenAI
        // gave it and leaves. Killed, it loses the sign-in.
        std::process::exit(1);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn it_stops_whatever_hangs() {
        let hangs = std::future::pending::<()>;
        assert!(stops(async {}, hangs(), STOP_WITHIN).await);
        assert!(!stops(hangs(), async {}, STOP_WITHIN).await);
        let began = tokio::time::Instant::now();
        assert!(!stops(hangs(), hangs(), STOP_WITHIN).await);
        assert_eq!(began.elapsed(), STOP_WITHIN);
    }

    /// Ended by itself, a renewal is told as what it was.
    #[test]
    fn a_renewal_ends_before_the_worker_does() {
        let waits = iii_harness_accounts::Clocks::default().act;
        assert!(provider_openai_codex::accounts::LAST_ON_STOP < waits);
        assert!(waits < STOP_WITHIN);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn every_signal_is_heard() {
        let mut signals = Signals::new().unwrap();
        for signal in ["-TERM", "-INT"] {
            let me = std::process::id().to_string();
            let mut kill = std::process::Command::new("kill");
            assert!(kill.args([signal, &me]).status().unwrap().success());
            signals.next().await;
        }
    }

    #[test]
    fn empty_and_comment_only_contents_have_no_keys() {
        assert!(!has_config_keys(""));
        assert!(!has_config_keys("\n\n"));
        assert!(!has_config_keys("# only a comment\n  # indented comment\n"));
        assert!(!has_config_keys("{}\n"));
        assert!(!has_config_keys("# comment\n{}\n"));
    }

    #[test]
    fn real_keys_are_detected() {
        assert!(has_config_keys("api_url: https://example.com\n"));
        assert!(has_config_keys("# comment\nmax_tokens: 8192\n"));
    }
}
