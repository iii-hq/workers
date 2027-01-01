//! One run of Claude Code that asks it for its models: a print-mode run that
//! reads its input from us, gets the `initialize` request of its control
//! protocol and no prompt, so it sends nothing to a model. Checked on Claude
//! Code 2.1.357.
//!
//! The same run then says what a conversation on each model starts at with
//! this person's settings: its effort, and whether it has Ultracode. The
//! model goes into the run's own flag settings (`apply_flag_settings`), which
//! are kept nowhere, and `get_settings` tells what then applies.
//!
//! The run gets an unreachable proxy, as the one for the commands does
//! (`catalog.rs`), in its `--settings` too: those win over the `env` of the
//! person's settings, which may name a proxy or a `NO_PROXY` of its own. With
//! gateway model discovery on, Claude Code asks the gateway for its models (`GET /v1/models`) after it answered, and lists
//! them from its cache in the next run: the gateway's address alone goes
//! past the proxy then, and the run outlives its answer by the time
//! discovery may take.

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::cli::{catalog, js};

/// The most a run may write to one request before it is given up.
const MAX_OUTPUT: u64 = 4 * 1024 * 1024;
/// How long a run gets to end by itself once its input is closed.
const LEAVES: Duration = Duration::from_secs(2);
/// Claude Code's own limit for discovery, and the longest one we wait out.
const DISCOVERY: Duration = Duration::from_millis(3_000);
const LONGEST_DISCOVERY: Duration = Duration::from_secs(30);
/// How long the run may take over what applies on the models (100 of them
/// take a second); those it did not get to stay unsaid.
const APPLIES: Duration = Duration::from_secs(5);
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

/// What a conversation on a model starts at when nothing is picked.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Applied {
    pub effort: Option<String>,
    pub ultracode: bool,
    /// The model has it, and the person did not turn workflows off.
    pub ultracode_available: bool,
}

/// Sends one request and reads what it is answered: `None` for an error, or
/// when the run ends.
async fn reply(
    stdin: &mut ChildStdin,
    stdout: &mut BufReader<ChildStdout>,
    id: &str,
    request: Value,
) -> Option<Value> {
    let request = json!({ "type": "control_request", "request_id": id, "request": request });
    stdin
        .write_all(format!("{request}\n").as_bytes())
        .await
        .ok()?;
    stdin.flush().await.ok()?;
    let mut stdout = stdout.take(MAX_OUTPUT);
    let mut line = Vec::new();
    loop {
        line.clear();
        if stdout.read_until(b'\n', &mut line).await.ok()? == 0 {
            return None;
        }
        // Its other lines (a `system` one comes first) are not for us.
        if let Ok(mut said) = serde_json::from_slice::<Value>(&line)
            && said["type"] == "control_response"
            && said["response"]["request_id"] == id
        {
            let failed = said["response"]["subtype"] == "error";
            return (!failed).then(|| said["response"]["response"].take());
        }
    }
}

/// A run that answered and still runs.
pub(super) struct Running {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Running {
    /// What applies on each of `models`, by id. Those it does not say
    /// (another may not run here) are left out, all of them by an older
    /// Claude Code.
    pub async fn applied(&mut self, models: Vec<String>) -> HashMap<String, Applied> {
        let mut all = HashMap::new();
        let ask = async {
            for (n, model) in models.into_iter().enumerate() {
                let request =
                    json!({ "subtype": "apply_flag_settings", "settings": { "model": &model } });
                let id = format!("model-{n}");
                if reply(&mut self.stdin, &mut self.stdout, &id, request)
                    .await
                    .is_none()
                {
                    // An older Claude Code takes none; this one, not this.
                    if n == 0 {
                        return;
                    }
                    continue;
                }
                let request = json!({ "subtype": "get_settings" });
                let id = format!("settings-{n}");
                let Some(said) = reply(&mut self.stdin, &mut self.stdout, &id, request).await
                else {
                    return;
                };
                let now = &said["applied"];
                let runs = now["model"].as_str().unwrap_or_default();
                if catalog::bare(runs) != catalog::bare(&model) {
                    continue;
                }
                let applied = Applied {
                    effort: now["effort"].as_str().map(str::to_string),
                    ultracode: now["ultracode"] == true,
                    ultracode_available: now["ultracodeAvailable"] == true,
                };
                all.insert(model, applied);
            }
        };
        let _ = tokio::time::timeout(APPLIES, ask).await;
        all
    }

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
    let (answer, running) = begin(claude_bin, env, &proxy, &settings, limit).await?;
    let models = answer["models"].as_array().cloned()?;
    Some((models, running))
}

/// What Claude Code says of fast mode when it is asked for.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct FastMode {
    /// `on`, `off` or `cooldown`.
    pub state: String,
    /// Why it is off, in Claude Code's own word.
    pub off: Option<String>,
}

/// Asks `claude_bin` whether `model` can run in fast mode, and why not. Checked
/// on Claude Code 2.1.358: the answer to `initialize` has it, and no request
/// goes to a model. This run reaches Anthropic, as every start of Claude Code
/// does: only there it learns what the account may use.
pub(crate) async fn fast_mode(
    claude_bin: &Path,
    env: &[(String, String)],
    model: Option<&str>,
    limit: Duration,
) -> Option<FastMode> {
    let mut settings = json!({
        "disableAllHooks": true, "fastMode": true, "env": { "DISABLE_TELEMETRY": "1" },
    });
    if let Some(model) = model {
        settings["model"] = model.into();
    }
    let (answer, running) = begin(claude_bin, env, &[], &settings, limit).await?;
    let word = |field: &str| answer[field].as_str().map(str::to_string);
    let said = word("fast_mode_state").map(|state| FastMode {
        state,
        off: word("fast_mode_disabled_reason"),
    });
    running.end_after(Duration::ZERO).await;
    said
}

/// Starts a run on `settings`, with `extra` in its environment too, and has it
/// answer `initialize`.
async fn begin(
    claude_bin: &Path,
    env: &[(String, String)],
    extra: &[(&str, &str)],
    settings: &Value,
    limit: Duration,
) -> Option<(Value, Running)> {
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
        .envs(extra.iter().copied())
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
    let mut stdout = BufReader::new(child.stdout.take()?);
    let request = json!({ "subtype": "initialize" });
    let answer = reply(&mut stdin, &mut stdout, REQUEST_ID, request);
    let answer = tokio::time::timeout(limit, answer).await.ok()??;
    Some((
        answer,
        Running {
            child,
            stdin,
            stdout,
        },
    ))
}
