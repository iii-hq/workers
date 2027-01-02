//! One server for the lifetime of the chat process.
use std::net::TcpListener;
use std::time::Duration;

use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use reqwest::{Client, Method, Response};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::sync::mpsc::{self, UnboundedReceiver};
use tokio::time::timeout;

use super::acp::{self, INTERNAL, INVALID, LIMIT, Refusal, SIGN_IN, refusal};
use super::stream::Events;
use crate::process::{self, AgentProcess, SpawnError, SpawnSpec};
use crate::rpc::{Inbound, MAX_FRAME_BYTES};

const WAIT: Duration = Duration::from_secs(20);
const MISSING_SESSION: i64 = -32002;
const LOST: &str = "The connection to OpenCode was lost. Send another message to resume.";

// The reader belongs to the same process group. Even a hard worker exit
// closes the only writer. Windows has a job object for the whole group.
#[cfg(unix)]
const WATCH: &str = r#"exec 3<&0
(read -r line <&3; kill -KILL -$$) >/dev/null 2>&1 &
exec "$@" 3<&-"#;

pub(crate) fn spawn(
    spec: &SpawnSpec<'_>,
    asks: bool,
) -> Result<(AgentProcess, UnboundedReceiver<Inbound>), SpawnError> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)
        .map_err(|_| SpawnError::Failed("Could not make an OpenCode password.".into()))?;
    let password = URL_SAFE_NO_PAD.encode(bytes);
    let mut env = spec.env.clone();
    env.retain(|k, _| {
        !k.eq_ignore_ascii_case("OPENCODE_SERVER_PASSWORD")
            && !k.eq_ignore_ascii_case("OPENCODE_PASSWORD")
    });
    env.insert("OPENCODE_PASSWORD".into(), password.clone());
    let port = TcpListener::bind(("127.0.0.1", 0))
        .and_then(|s| s.local_addr())
        .map_err(|_| SpawnError::Failed("Could not get a local port for OpenCode.".into()))?
        .port();
    #[cfg(unix)]
    let (command, mut args) = (
        "/bin/sh",
        vec!["-c".into(), WATCH.into(), "sh".into(), spec.command.into()],
    );
    #[cfg(not(unix))]
    let (command, mut args) = (spec.command, Vec::new());
    args.extend([
        "serve".into(),
        // As OpenCode's own app starts it: it takes the password out of its
        // environment before anything can run there, and ends with its input.
        // One that doesn't know this doesn't start, and the chat goes over ACP.
        "--stdio".into(),
        "--hostname=127.0.0.1".into(),
        format!("--port={port}"),
    ]);
    let variables: serde_json::Map<String, Value> = process::env_of(spec)
        .0
        .into_iter()
        .filter(|(key, _)| {
            !key.eq_ignore_ascii_case("OPENCODE_PASSWORD")
                && !key.eq_ignore_ascii_case("OPENCODE_SERVER_PASSWORD")
                && key != super::SETTINGS
                && key != crate::gateway::WORD
        })
        .map(|(k, v)| (k, Value::String(v)))
        .collect();
    let launch = SpawnSpec {
        command,
        args: &args,
        env: &env,
        ..*spec
    };
    let (mut process, inbound) = process::start(&launch, true, move |stdout, stdin, stderr| {
        let (tx, rx) = mpsc::channel(1);
        let (stderr, pid) = stderr.expect("both pipes");
        tokio::spawn(drain(stdout, port, tx.clone()));
        tokio::spawn(drain(stderr, port, tx));
        acp::connect(move |pipe| async move {
            super::bridge::run(pipe, rx, pid, password, asks, Value::Object(variables)).await;
            drop(stdin);
        })
    })?;
    process.missing_session = Some(MISSING_SESSION);
    Ok((process, inbound))
}

/// Startup lines and subsequent diagnostics are private to the process.
async fn drain(reader: impl AsyncRead + Unpin, port: u16, ready: mpsc::Sender<String>) {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    let expected = format!("http://127.0.0.1:{port}");
    while !ready.is_closed() {
        line.clear();
        match (&mut reader).take(8193).read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => return,
            Ok(n) if n > 8192 => break,
            _ => {}
        }
        if line.ends_with(b"\n")
            && let Ok(text) = std::str::from_utf8(&line)
            && let Ok(ready_line) = serde_json::from_str::<Value>(text.trim())
            && let Some(address) = ready_line["url"].as_str()
            && address.trim_end_matches('/') == expected
        {
            let _ = ready.try_send(expected);
            break;
        }
    }
    drop(ready);
    let _ = tokio::io::copy(&mut reader, &mut tokio::io::sink()).await;
}

#[derive(Clone)]
pub(super) struct Server {
    client: Client,
    address: String,
    password: String,
    basic: String,
}

pub(super) fn lost() -> Refusal {
    refusal(INTERNAL, LOST)
}

pub(super) fn id(value: &Value) -> Result<&str, Refusal> {
    value
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
        .ok_or_else(|| refusal(INVALID, "OpenCode gave an invalid id."))
}

pub(super) fn error(status: Option<u64>) -> Refusal {
    match status {
        Some(401 | 403) => refusal(
            SIGN_IN,
            "OpenCode could not sign in. Check its credentials.",
        ),
        Some(429) => refusal(LIMIT, "OpenCode reached a usage limit. Try again later."),
        Some(503 | 529) => refusal(INTERNAL, "OpenCode is busy. Try again later."),
        _ => refusal(INTERNAL, "OpenCode could not complete the request."),
    }
}

// A package launcher can start the actual CLI as its child.
fn owned(leader: u32, reported: &Value) -> bool {
    let Some(pid) = reported
        .as_u64()
        .and_then(|p| u32::try_from(p).ok())
        .filter(|p| *p > 0)
    else {
        return false;
    };
    #[cfg(unix)]
    {
        // SAFETY: getpgid takes only a pid and reads no caller memory.
        let group = unsafe { libc::getpgid(pid as libc::pid_t) };
        group > 0 && group as u32 == leader
    }
    #[cfg(not(unix))]
    {
        pid == leader
    }
}

impl Server {
    pub(super) async fn open(
        mut ready: mpsc::Receiver<String>,
        pid: u32,
        password: String,
    ) -> Result<(Self, String, Events), Refusal> {
        let address = timeout(WAIT, ready.recv())
            .await
            .ok()
            .flatten()
            .ok_or_else(|| refusal(INTERNAL, "OpenCode did not announce its local server."))?;
        let client = Client::builder()
            .no_proxy()
            .retry(reqwest::retry::never())
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|_| lost())?;
        let basic = STANDARD.encode(format!("opencode:{password}"));
        let server = Self {
            client,
            address,
            password,
            basic,
        };
        let info = server.get("info").await?;
        let version = info["version"]
            .as_str()
            .filter(|v| super::second(Some(v)) && owned(pid, &info["pid"]))
            .ok_or_else(|| {
                refusal(
                    INTERNAL,
                    "This server did not identify itself as OpenCode 2.",
                )
            })?;
        let response = timeout(WAIT, server.send(Method::GET, "event", None))
            .await
            .map_err(|_| lost())??;
        let events = Events::subscribe(response, &server).await?;
        Ok((server, version.to_string(), events))
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Response, Refusal> {
        let lookup = method == Method::GET && path.starts_with("session/");
        let request = self
            .client
            .request(method, format!("{}/api/{path}", self.address))
            .basic_auth("opencode", Some(&self.password));
        let request = if path == "event" {
            request.header("accept", "text/event-stream")
        } else {
            request
        };
        let request = match body {
            Some(body) => request.json(&body),
            None => request,
        };
        let response = request.send().await.map_err(|_| lost())?;
        if lookup && response.status() == 404 {
            let body = self.read(response).await?;
            if body["_tag"] == "SessionNotFoundError"
                && body["sessionID"].as_str() == path.strip_prefix("session/")
            {
                return Err(refusal(
                    MISSING_SESSION,
                    "OpenCode no longer has this session.",
                ));
            }
            return Err(lost());
        }
        if !response.status().is_success() {
            return Err(error(Some(response.status().as_u16().into())));
        }
        Ok(response)
    }

    // A command can await the person's answer. The event loop keeps
    // reading while its HTTP request is outstanding.
    pub(super) async fn command(&self, path: &str, body: Value) -> Result<(), Refusal> {
        self.send(Method::POST, path, Some(body)).await.map(drop)
    }

    pub(super) fn decode(&self, bytes: &[u8]) -> Result<Value, Refusal> {
        let text = std::str::from_utf8(bytes).map_err(|_| lost())?;
        let safe = text
            .replace(&self.password, "[redacted]")
            .replace(&self.basic, "[redacted]");
        serde_json::from_str(&safe)
            .map_err(|_| refusal(INTERNAL, "OpenCode sent an unreadable response."))
    }

    pub(super) async fn get(&self, path: &str) -> Result<Value, Refusal> {
        self.call(Method::GET, path, None).await
    }

    pub(super) async fn post(&self, path: &str, body: Value) -> Result<Value, Refusal> {
        self.call(Method::POST, path, Some(body)).await
    }

    pub(super) async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, Refusal> {
        timeout(WAIT, async {
            let response = self.send(method, path, body).await?;
            self.read(response).await
        })
        .await
        .map_err(|_| lost())?
    }

    async fn read(&self, mut response: Response) -> Result<Value, Refusal> {
        if response.status() == 204 {
            return Ok(Value::Null);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| lost())? {
            if bytes.len() + chunk.len() > MAX_FRAME_BYTES {
                return Err(refusal(INTERNAL, "OpenCode's answer was too large."));
            }
            bytes.extend_from_slice(&chunk);
        }
        self.decode(&bytes)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Prevents a server that ignores stdin from surviving its worker.
    /// Close only the worker's pipe, leaving the process guard alive.
    #[tokio::test]
    async fn losing_the_writer_ends_the_group() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("wait");
        std::fs::write(&script, "#!/bin/sh\nexec /bin/sleep 60\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let spec = SpawnSpec {
            command: script.to_str().unwrap(),
            args: &[],
            env: &Default::default(),
            engine_url: None,
            iii_env: &[],
            session: None,
            path: None,
            cwd: dir.path(),
            also: &[],
        };
        let (mut child, _) = spawn(&spec, false).unwrap();
        child.rpc.close_input();
        let exit = timeout(Duration::from_secs(5), child.wait()).await.unwrap();
        assert_eq!(exit.signal, Some(libc::SIGKILL));
    }
}
