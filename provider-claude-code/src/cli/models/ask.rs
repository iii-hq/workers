//! One run of Claude Code that asks it for its models: a print-mode run that
//! reads its input from us, gets the `initialize` request of its control
//! protocol and no prompt, so it sends nothing to a model. Checked on Claude
//! Code 2.1.357.
//!
//! The run gets an unreachable proxy, as the one for the commands does
//! (`catalog.rs`), in its `--settings` too: those win over the `env` of the
//! person's settings, which may name a proxy or a `NO_PROXY` of its own. With gateway model discovery on, Claude Code asks the
//! gateway for its models (`GET /v1/models`) after it answered, and lists
//! them from its cache in the next run: the gateway's address alone goes
//! past the proxy then, and the run outlives its answer by the time
//! discovery may take.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::cli::js;

/// The most a run may write before it is given up.
const MAX_OUTPUT: u64 = 4 * 1024 * 1024;
/// How long a run gets to end by itself once its input is closed.
const LEAVES: Duration = Duration::from_secs(2);
/// Claude Code's own limit for discovery, and the longest one we wait out.
const DISCOVERY: Duration = Duration::from_millis(3_000);
const LONGEST_DISCOVERY: Duration = Duration::from_secs(30);
const REQUEST_ID: &str = "models";
const UNREACHABLE: &str = "http://127.0.0.1:9";

/// The gateway Claude Code finds models at.
#[derive(Debug, PartialEq)]
pub(super) struct Gateway {
    /// Its address as `NO_PROXY` takes it: the host, with the port when the
    /// URL names one.
    pub address: String,
    /// How long discovery may take.
    pub takes: Duration,
}

/// The gateway whose models Claude Code looks up, when discovery is on: the
/// variables of its settings win over the ones it starts with, as in Claude
/// Code. Anthropic's own API is no gateway.
pub(super) fn gateway(settings: &Value, env: &[(String, String)]) -> Option<Gateway> {
    let var = |name: &str| -> String {
        let set = settings.get("env").and_then(|e| e.get(name));
        let text = match set {
            Some(value) => js::to_string(value),
            None => env
                .iter()
                .rev()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
                .unwrap_or_default(),
        };
        js::trim(&text).to_string()
    };
    let on = var("CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY").to_ascii_lowercase();
    if matches!(on.as_str(), "" | "0" | "false") {
        return None;
    }
    let url = reqwest::Url::parse(&var("ANTHROPIC_BASE_URL")).ok()?;
    let host = url.host_str()?;
    if host == "anthropic.com" || host.ends_with(".anthropic.com") {
        return None;
    }
    let takes = var("CLAUDE_CODE_GATEWAY_MODEL_DISCOVERY_TIMEOUT_MS")
        .parse::<u64>()
        .ok()
        .filter(|ms| *ms > 0)
        .map_or(DISCOVERY, Duration::from_millis);
    Some(Gateway {
        address: match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_string(),
        },
        takes: takes.min(LONGEST_DISCOVERY),
    })
}

/// A run that answered and still runs.
pub(super) struct Running {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Running {
    /// Lets it run for `more`, then ends it.
    pub async fn end_after(self, more: Duration) {
        let Self {
            mut child,
            stdin,
            mut stdout,
        } = self;
        // Read on: one that writes into a full pipe would stop there.
        let mut nowhere = tokio::io::sink();
        if !more.is_zero() {
            let rest = tokio::io::copy(&mut stdout, &mut nowhere);
            let _ = tokio::time::timeout(more, rest).await;
        }
        drop(stdin);
        let ends = async {
            let _ = tokio::io::copy(&mut stdout, &mut nowhere).await;
            let _ = child.wait().await;
        };
        if tokio::time::timeout(LEAVES, ends).await.is_err() {
            let _ = child.kill().await;
        }
    }
}

/// Asks `claude_bin` for its models: the rows of its answer, and the run.
/// `None` when it cannot start, ends or takes longer than `limit` without an
/// answer, or answers something else (an older Claude Code).
pub(super) async fn ask(
    claude_bin: &Path,
    env: &[(String, String)],
    gateway: Option<&Gateway>,
    limit: Duration,
) -> Option<(Vec<Value>, Running)> {
    let past_proxy = gateway.map_or("", |g| g.address.as_str());
    let proxy = [
        ("HTTPS_PROXY", UNREACHABLE),
        ("https_proxy", UNREACHABLE),
        ("HTTP_PROXY", UNREACHABLE),
        ("http_proxy", UNREACHABLE),
        ("NO_PROXY", past_proxy),
        ("no_proxy", past_proxy),
    ];
    // Telemetry it cannot send it would keep in the person's folder.
    let mut settings = json!({ "disableAllHooks": true, "env": { "DISABLE_TELEMETRY": "1" } });
    // It can open a password manager, and only a gateway is asked with a key.
    if gateway.is_none() {
        settings["apiKeyHelper"] = "".into();
    }
    for (name, value) in proxy {
        settings["env"][name] = value.into();
    }
    let settings = settings.to_string();
    let mut command = Command::new(claude_bin);
    command
        .args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--no-session-persistence",
            "--settings",
            settings.as_str(),
            "--strict-mcp-config",
            "--mcp-config",
            r#"{"mcpServers":{}}"#,
        ])
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .envs(proxy)
        .env("DISABLE_TELEMETRY", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        // One given up midway ends too.
        .kill_on_drop(true);
    if let Some((_, home)) = env.iter().rev().find(|(k, v)| k == "HOME" && !v.is_empty()) {
        command.current_dir(home);
    }
    let mut child = command.spawn().ok()?;
    let mut stdin = child.stdin.take()?;
    let mut stdout = BufReader::new(child.stdout.take()?).take(MAX_OUTPUT);
    let models = tokio::time::timeout(limit, async {
        let request = json!({
            "type": "control_request",
            "request_id": REQUEST_ID,
            "request": { "subtype": "initialize" },
        });
        stdin
            .write_all(format!("{request}\n").as_bytes())
            .await
            .ok()?;
        stdin.flush().await.ok()?;
        let mut line = Vec::new();
        loop {
            line.clear();
            if stdout.read_until(b'\n', &mut line).await.ok()? == 0 {
                return None;
            }
            // Its other lines (a `system` one comes first) are not for us.
            if let Ok(said) = serde_json::from_slice::<Value>(&line)
                && said["type"] == "control_response"
                && said["response"]["request_id"] == REQUEST_ID
            {
                return said["response"]["response"]["models"].as_array().cloned();
            }
        }
    })
    .await
    .ok()??;
    let stdout = stdout.into_inner();
    Some((
        models,
        Running {
            child,
            stdin,
            stdout,
        },
    ))
}
