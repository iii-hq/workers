//! End-to-end test: an `iii` engine, the `ade` worker, and a test client that
//! drives the worker through its HTTP port, the `/ws` proxy, its
//! configuration entry and its observable functions.
//!
//! The engine, in this order:
//!   - `III_ENGINE_BIN` (or `III_BIN`): that binary, started here on an
//!     ephemeral port with an engine-only config in a temp dir;
//!   - `III_ENGINE_WS_URL`: an engine already running there (one no other
//!     `ade` worker is connected to, since the test's worker hosts the
//!     `ade::*` functions);
//!   - `iii` on `PATH`, started here, when it is 0.26 or later.
//!
//! The worker listens on ephemeral ports and keeps its data in the temp dir.
//! Without an engine the test prints why and skips; with `III_E2E_REQUIRE`
//! set it fails instead. A failed run keeps the temp dir (engine and worker
//! logs) and prints where it is. Every engine-backed test runs with a throwaway
//! `HOME`, so a developer's own `~/.iii` is never touched.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use iii_sdk::runtime::{IIIConnectionState, WorkerIdentityMode, WorkerMetadata};
use iii_sdk::{CallRequest, Capture, Error, RegisterFunction, Source};
use iii_sdk::{IIIClient, InitOptions, ObserverHandle, ObserverState, register_worker};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::server::Request;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::{Error as WsError, Message, http};
use uuid::Uuid;

/// The oldest engine (major, minor) the test runs against: the first with
/// observable functions.
const MIN_ENGINE: (u64, u64) = (0, 26);

enum EngineSource {
    Spawn(PathBuf),
    Running(String),
}

/// Which engine the test uses, or why there is none.
fn engine_source() -> Result<EngineSource, String> {
    for var in ["III_ENGINE_BIN", "III_BIN"] {
        if let Some(bin) = std::env::var_os(var).filter(|value| !value.is_empty()) {
            return Ok(EngineSource::Spawn(bin.into()));
        }
    }
    if let Some(url) = std::env::var("III_ENGINE_WS_URL")
        .ok()
        .filter(|value| !value.is_empty())
    {
        return Ok(EngineSource::Running(url));
    }
    let bin = which::which("iii").map_err(|_| {
        "no engine: set III_ENGINE_BIN, III_BIN or III_ENGINE_WS_URL, or put iii 0.26 or later on PATH"
            .to_string()
    })?;
    match engine_version(&bin) {
        Some(version) if version >= MIN_ENGINE => Ok(EngineSource::Spawn(bin)),
        Some((major, minor)) => Err(format!(
            "{} is iii {major}.{minor}; this test needs {}.{} or later (set III_ENGINE_BIN)",
            bin.display(),
            MIN_ENGINE.0,
            MIN_ENGINE.1,
        )),
        None => Err(format!("{} --version printed no version", bin.display())),
    }
}

/// `(major, minor)` from `iii --version` (`0.26.0` or `iii 0.26.0`).
fn engine_version(bin: &Path) -> Option<(u64, u64)> {
    let output = Command::new(bin).arg("--version").output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let version = text
        .split_whitespace()
        .find(|word| word.starts_with(|c: char| c.is_ascii_digit()))?;
    let mut parts = version.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("bind an ephemeral port")
        .port()
}

/// `true` in the child, which goes on with `test`. The parent runs `test` in a
/// child with a private `HOME`, which the engine and the worker inherit (they and
/// the SDK client would otherwise write `iii ps` markers under the real
/// `~/.iii/run`), fails when the child fails, and returns `false`, so it stops.
fn in_private_home(test: &str) -> bool {
    if std::env::var_os("ADE_E2E_CHILD").is_some() {
        return true;
    }
    let home = tempfile::tempdir().expect("tempdir");
    let output = Command::new(std::env::current_exe().expect("test binary"))
        .args(["--exact", test, "--nocapture"])
        .env("HOME", home.path())
        .env("ADE_E2E_CHILD", "1")
        .output()
        .expect("run the test in a private HOME");
    let (stdout, stderr) = (
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    // A filter that matches nothing also exits 0.
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{stdout}\n{stderr}"
    );
    eprint!("{stderr}");
    false
}

/// No engine to run against: skip, or fail under `III_E2E_REQUIRE`.
fn skip(reason: &str) -> Option<Harness> {
    if std::env::var_os("III_E2E_REQUIRE").is_some() {
        panic!("III_E2E_REQUIRE is set and the end-to-end test cannot run: {reason}");
    }
    eprintln!("skipping: {reason}");
    None
}

struct Harness {
    dir: PathBuf,
    engine: Option<Child>,
    worker: Child,
    engine_url: String,
    client: IIIClient,
    http_port: u16,
    rebound_http_port: u16,
    config_id: String,
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.client.shutdown();
        let _ = self.worker.kill();
        let _ = self.worker.wait();
        if let Some(engine) = self.engine.as_mut() {
            let _ = engine.kill();
            let _ = engine.wait();
        }
        if std::thread::panicking() {
            eprintln!("engine and worker logs kept in {}", self.dir.display());
        } else {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// Start the engine named by `III_ENGINE_BIN` on an ephemeral port with an
/// engine-only config: the worker manager and the configuration worker.
fn spawn_engine(bin: &Path, dir: &Path) -> Result<(String, Child), String> {
    let port = free_port();
    let config = format!(
        "workers:
  - name: iii-worker-manager
    config:
      host: 127.0.0.1
      port: {port}
  - name: configuration
    config:
      adapter:
        name: fs
        config:
          directory: {dir}/configuration
",
        dir = dir.display(),
    );
    let config_path = dir.join("engine.yaml");
    std::fs::write(&config_path, config).map_err(|e| format!("write engine config: {e}"))?;
    let log = std::fs::File::create(dir.join("engine.log"))
        .map_err(|e| format!("create engine log: {e}"))?;
    let child = Command::new(bin)
        .arg("--no-update-check")
        .arg("--config")
        .arg(&config_path)
        .current_dir(dir)
        .env("III_TELEMETRY_ENABLED", "false")
        .stdout(Stdio::null())
        .stderr(log)
        .spawn()
        .map_err(|e| format!("start {}: {e}", bin.display()))?;
    Ok((format!("ws://127.0.0.1:{port}"), child))
}

/// Resolves once the engine answers and its configuration worker serves
/// (a missing entry answers `NOT_FOUND`).
async fn engine_ready(client: &IIIClient, max: Duration) -> bool {
    let deadline = Instant::now() + max;
    while Instant::now() < deadline {
        let answer = client
            .call(CallRequest {
                function_id: "configuration::get".to_string(),
                payload: json!({ "id": "ade-integration-readiness-probe" }),
                action: None,
                timeout_ms: Some(1_000),
            })
            .await;
        match answer {
            Ok(_) => return true,
            Err(error) if error.to_string().to_ascii_uppercase().contains("NOT_FOUND") => {
                return true;
            }
            Err(_) => sleep(Duration::from_millis(200)).await,
        }
    }
    false
}

/// Start the worker. A second start in the same dir goes on in the same log.
fn spawn_worker(dir: &Path, engine_url: &str, config_id: &str, http_port: u16) -> Child {
    let log = std::fs::File::options()
        .create(true)
        .append(true)
        .open(dir.join("ade.log"))
        .expect("create the worker log");
    Command::new(env!("CARGO_BIN_EXE_ade"))
        .args([
            "--url",
            engine_url,
            "--config",
            concat!(env!("CARGO_MANIFEST_DIR"), "/config.yaml"),
            "--http-port",
            &http_port.to_string(),
            "--http-host",
            "127.0.0.1",
        ])
        .current_dir(dir)
        .env("III_CONFIG_NAME", config_id)
        .env("III_COMPOSE_DIR", dir)
        .stdout(Stdio::null())
        .stderr(log)
        .spawn()
        .expect("start the ade worker")
}

async fn boot() -> Option<Harness> {
    let source = match engine_source() {
        Ok(source) => source,
        Err(reason) => return skip(&reason),
    };
    let dir = std::env::temp_dir().join(format!("ade-integration-{}", Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("configuration")).expect("create the test dir");

    let (engine_url, engine) = match source {
        EngineSource::Running(url) => (url, None),
        EngineSource::Spawn(bin) => match spawn_engine(&bin, &dir) {
            Ok((url, child)) => (url, Some(child)),
            Err(reason) => {
                let _ = std::fs::remove_dir_all(&dir);
                return skip(&reason);
            }
        },
    };

    let config_id = format!("console-integration-{}", Uuid::new_v4());
    let http_port = free_port();
    let rebound_http_port = free_port();
    let worker = spawn_worker(&dir, &engine_url, &config_id, http_port);

    let client = register_worker(&engine_url, InitOptions::default());
    let harness = Harness {
        dir,
        engine,
        worker,
        engine_url,
        client,
        http_port,
        rebound_http_port,
        config_id,
    };
    if !engine_ready(&harness.client, Duration::from_secs(30)).await {
        let reason = format!("no engine answered at {}", harness.engine_url);
        drop(harness);
        return skip(&reason);
    }
    assert!(
        wait_for_listen(harness.http_port, Duration::from_secs(20)).await,
        "the ade worker never listened on {} (logs in {})",
        harness.http_port,
        harness.dir.display(),
    );
    Some(harness)
}

async fn wait_for_listen(port: u16, max: Duration) -> bool {
    let deadline = Instant::now() + max;
    while Instant::now() < deadline {
        if TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            return true;
        }
        sleep(Duration::from_millis(100)).await;
    }
    false
}

/// The payload as the console sent it: a call through an observer carries
/// the `_caller_worker_id` stamp the engine adds to every call a worker
/// makes.
fn without_caller(mut value: Value) -> Value {
    if let Some(fields) = value.as_object_mut() {
        fields.remove("_caller_worker_id");
    }
    value
}

/// Register `id` as a target that forwards what it receives.
fn recording_target(client: &IIIClient, id: &str) -> UnboundedReceiver<Value> {
    let (tx, rx) = unbounded_channel();
    client.register_function(
        id,
        RegisterFunction::new(move |event: Value| {
            let _ = tx.send(without_caller(event));
            Ok::<_, Error>(json!({}))
        }),
    );
    rx
}

/// Register `id` as a target of an output-only observer: forwards the
/// envelope's `output` (null when the call carried none).
fn output_target(client: &IIIClient, id: &str) -> UnboundedReceiver<Value> {
    let (tx, rx) = unbounded_channel();
    client.register_function(
        id,
        RegisterFunction::new(move |envelope: Value| {
            let _ = tx.send(envelope.get("output").cloned().unwrap_or(Value::Null));
            Ok::<_, Error>(json!({}))
        }),
    );
    rx
}

async fn next_event(rx: &mut UnboundedReceiver<Value>, what: &str) -> Value {
    timeout(Duration::from_secs(10), rx.recv())
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
        .unwrap_or_else(|| panic!("channel closed waiting for {what}"))
}

/// Whether `event`, a `ade::ui::on-assets-changed` event, is an `op`
/// about `path`.
fn is_asset_event(event: &Value, op: &str, path: &str) -> bool {
    let about = match op {
        "set" => &event["asset"]["path"],
        _ => &event["path"],
    };
    event["op"] == op && about == path
}

/// The next `ade::ui::on-assets-changed` event of `op` about `path`,
/// skipping events about other assets (the console's own UI among them).
async fn asset_event(rx: &mut UnboundedReceiver<Value>, op: &str, path: &str) -> Value {
    loop {
        let event = next_event(rx, &format!("an assets `{op}` of {path}")).await;
        if is_asset_event(&event, op, path) {
            return event;
        }
    }
}

/// [`asset_event`] for a default observer: the next envelope whose output is
/// an `op` about `path`.
async fn asset_envelope(rx: &mut UnboundedReceiver<Value>, op: &str, path: &str) -> Value {
    loop {
        let envelope = next_event(rx, &format!("an assets `{op}` envelope of {path}")).await;
        if is_asset_event(&envelope["output"], op, path) {
            return envelope;
        }
    }
}

async fn active(observer: &ObserverHandle, what: &str) {
    timeout(Duration::from_secs(10), observer.ready())
        .await
        .unwrap_or_else(|_| panic!("{what} never became active"))
        .unwrap_or_else(|error| panic!("{what} was refused: {error}"));
}

/// Waits until the provider rejects `observer` and returns the code.
async fn rejected(observer: &ObserverHandle, what: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if observer.state() == ObserverState::Error {
            return observer
                .reason()
                .map(|reason| reason.code)
                .unwrap_or_default();
        }
        assert!(
            Instant::now() < deadline,
            "{what} was never rejected (state {:?})",
            observer.state()
        );
        sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn end_to_end_http_ws_proxy_and_configuration_rebind() {
    if !in_private_home("end_to_end_http_ws_proxy_and_configuration_rebind") {
        return;
    }
    let Some(harness) = boot().await else {
        return;
    };
    let client = &harness.client;
    let http_port = harness.http_port;
    let rebound_http_port = harness.rebound_http_port;

    let base = format!("http://127.0.0.1:{http_port}");

    // 1. GET / -> 200, contains the SPA root.
    let res = reqwest::get(&base).await.expect("GET / failed");
    assert!(res.status().is_success(), "GET / returned {}", res.status());
    let ctype = res
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    assert!(
        ctype.starts_with("text/html"),
        "Content-Type for / was {ctype:?}"
    );
    let body = res.text().await.expect("GET / body");
    assert!(
        body.contains("id=\"root\""),
        "GET / did not include the SPA mount point; body starts with: {}",
        body.chars().take(200).collect::<String>(),
    );

    // 2. Pluck the first asset href out of index.html and GET it.
    let asset_path = parse_first_asset(&body).expect("no asset link in index.html");
    let asset_url = resolve_asset_url(&base, &asset_path);
    let res = reqwest::get(&asset_url)
        .await
        .unwrap_or_else(|e| panic!("GET {asset_url} failed: {e}"));
    assert!(
        res.status().is_success(),
        "GET {asset_url} returned {}",
        res.status()
    );
    let cache = res
        .headers()
        .get(reqwest::header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    assert!(
        cache.contains("immutable"),
        "asset Cache-Control did not include 'immutable': {cache:?}"
    );

    // 3. GET /missing -> 404.
    let res = reqwest::get(format!("{base}/this/does/not/exist"))
        .await
        .expect("GET /missing failed");
    assert_eq!(res.status().as_u16(), 404, "GET /missing must 404");

    // 4. Open /ws and observe the engine on the other end. We send a
    //    syntactically-valid iii control frame and expect ANY frame
    //    back from the engine — that proves the proxy is forwarding
    //    bidirectionally. We don't care about the semantic response.
    let ws_url = format!("ws://127.0.0.1:{http_port}/ws");
    let (mut ws, _resp) = tokio_tungstenite::connect_async(&ws_url)
        .await
        .unwrap_or_else(|e| panic!("WS connect to {ws_url} failed: {e}"));

    let probe = serde_json::json!({
        "id": "console-int-test-1",
        "type": "ping",
    });
    ws.send(Message::text(probe.to_string()))
        .await
        .expect("WS send failed");

    let frame = timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("WS recv timed out — proxy isn't forwarding");
    let frame = frame
        .expect("WS stream ended before any frame")
        .expect("WS recv error");
    match frame {
        Message::Text(_) | Message::Binary(_) | Message::Ping(_) | Message::Pong(_) => {
            // Good — the engine sent something through the proxy.
        }
        Message::Close(_) | Message::Frame(_) => {
            panic!("proxy closed the WS without forwarding a real frame: {frame:?}");
        }
    }

    let _ = ws.close(None).await;

    // 5. Change the authoritative configuration entry and prove the same
    // process moves to the new listener: replacement serves, status updates,
    // and the original port stops accepting new connections.
    let deadline = Instant::now() + Duration::from_secs(10);
    let current = loop {
        match client
            .call(
                CallRequest {
                    function_id: "configuration::get".to_string(),
                    payload: serde_json::json!({ "id": harness.config_id }),
                    action: None,
                    timeout_ms: Some(2_000),
                }
                .namespace("default"),
            )
            .await
        {
            Ok(value) => break value,
            Err(error) => {
                assert!(
                    Instant::now() < deadline,
                    "configuration::get never became callable: {error}"
                );
                sleep(Duration::from_millis(100)).await;
            }
        }
    };
    let mut value = current["value"].clone();
    value["http_port"] = json!(rebound_http_port);
    client
        .call(
            CallRequest {
                function_id: "configuration::set".to_string(),
                payload: serde_json::json!({
                    "id": harness.config_id,
                    "value": value,
                }),
                action: None,
                timeout_ms: Some(5_000),
            }
            .namespace("default"),
        )
        .await
        .expect("configuration::set failed");

    assert!(
        wait_for_listen(rebound_http_port, Duration::from_secs(8)).await,
        "rebound ADE port never started listening"
    );
    let rebound_base = format!("http://127.0.0.1:{rebound_http_port}");
    let rebound = reqwest::get(format!("{rebound_base}/"))
        .await
        .expect("GET / on rebound port failed");
    assert!(rebound.status().is_success());

    let status = client
        .call(CallRequest {
            function_id: "ade::status".to_string(),
            payload: serde_json::json!({}),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await
        .expect("ade::status failed after rebind");
    assert_eq!(status["http_port"], rebound_http_port);
    assert_eq!(status["url"], rebound_base);

    let old_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if TcpStream::connect(("127.0.0.1", http_port)).await.is_err() {
            break;
        }
        assert!(
            Instant::now() < old_deadline,
            "original ADE port kept accepting connections after rebind"
        );
        sleep(Duration::from_millis(100)).await;
    }

    // 6. Observe ade::workspace::on-changed: the console rings a new
    //    observer once it is active.
    let mut rung = output_target(client, "integration::workspace-rung");
    let observer = client.observe(
        Source::function("ade::workspace::on-changed").capture([Capture::Output]),
        "integration::workspace-rung",
    );
    active(&observer, "the ade::workspace::on-changed observer").await;
    // The ring is a call of the function for this observer; its envelope's
    // `output` is the function's output, the empty event.
    assert_eq!(next_event(&mut rung, "the workspace ring").await, json!({}));
    observer.dispose().await.expect("dispose failed");

    // 7. A theme an agent sets, up to the window that shows it.
    themes(client).await;

    // 8. A setting an agent changes, and what the person can undo.
    settings(client).await;

    // 9. Injectable UI.
    ui_assets(client, &rebound_base).await;

    harness.client.shutdown_async().await;
}

/// `ade::settings::*` against the engine: the change and what it was before are
/// both in `configuration`, where every browser reads them.
async fn settings(client: &IIIClient) {
    let value = async |id: &str| {
        configuration(client, "get", json!({ "id": id, "raw": true }))
            .await
            .unwrap_or_else(|error| panic!("{id}: {error}"))["value"]
            .clone()
    };
    let set = |changes: Value| {
        CallRequest::new("ade::settings::set", json!({ "changes": changes }))
            .metadata(json!({ "__harness_session": "chat-1" }))
            .timeout(Duration::from_secs(10))
    };
    let said = client
        .call(set(json!({ "console-interface-theme": "dark" })))
        .await
        .expect("ade::settings::set failed");
    assert_eq!(said["changed"], true, "{said}");
    assert_eq!(value("console-interface-theme").await, "dark");
    assert_eq!(
        value("console-settings-by-agent").await,
        json!([{
            "id": "console-interface-theme", "was": null, "now": "dark", "session_id": "chat-1"
        }])
    );

    let listed = client
        .call(CallRequest::new("ade::settings::list", json!({})))
        .await
        .expect("ade::settings::list failed");
    let listed = listed["settings"].as_array().expect("a list");
    assert!(
        listed
            .iter()
            .any(|one| one["id"] == "console-interface-theme" && one["value"] == "dark"),
        "{listed:?}"
    );

    // One wrong value, and nothing of the call counts.
    let wrong = json!({ "console-menu-opacity": 60, "console-style": "ade:calm" });
    match client.call(set(wrong)).await {
        Err(Error::Remote { code, .. }) => assert_eq!(code, "SETTINGS_INVALID"),
        other => panic!("a setting that isn't for agents was taken: {other:?}"),
    }
    assert_eq!(value("console-menu-opacity").await, Value::Null);
    for id in ["console-interface-theme", "console-settings-by-agent"] {
        configuration(client, "set", json!({ "id": id, "value": null }))
            .await
            .unwrap_or_else(|error| panic!("{id}: {error}"));
    }
}

/// `ade::themes::*` against the engine: a window observes the doorbell, reads
/// the change an agent made in its chat, says that it shows it, and the
/// agent's call answers so.
async fn themes(client: &IIIClient) {
    async fn call(client: &IIIClient, name: &str, payload: Value) -> Value {
        client
            .call(CallRequest {
                function_id: format!("ade::themes::{name}"),
                payload,
                action: None,
                timeout_ms: Some(10_000),
            })
            .await
            .unwrap_or_else(|error| panic!("ade::themes::{name} failed: {error}"))
    }
    let mut rung = output_target(client, "integration::themes-rung");
    let observer = client.observe(
        Source::function("ade::themes::on-changed").capture([Capture::Output]),
        "integration::themes-rung",
    );
    active(&observer, "the ade::themes::on-changed observer").await;
    assert_eq!(next_event(&mut rung, "the first ring").await, json!({}));

    // As the harness calls it for a chat.
    let asked = async {
        let request = CallRequest::new(
            "ade::themes::set",
            json!({ "name": "Forest", "dark": { "background": "#102018" } }),
        )
        .metadata(json!({ "__harness_session": "chat-1" }))
        .timeout(Duration::from_secs(10));
        client.call(request).await.expect("ade::themes::set failed")
    };
    let window = async {
        loop {
            next_event(&mut rung, "the ring of a change").await;
            let read = call(client, "read", json!({})).await;
            let Some(change) = read.get("change") else {
                continue;
            };
            assert_eq!(change["session_id"], "chat-1");
            assert_eq!(read["themes"][0]["id"], change["theme_id"]);
            let shown = json!({ "change": change["id"], "adjusted": ["warning"], "visible": true });
            assert_eq!(call(client, "shown", shown).await, json!({ "ok": true }));
            return;
        }
    };
    let (said, ()) = tokio::join!(asked, window);
    assert_eq!(said["shown"], true, "{said:#}");
    assert_eq!(said["adjusted"], json!(["warning"]));
    // The engine's own keys in a call are fine, a misspelled one is refused.
    let wrong = json!({ "id": said["id"], "drak": { "background": "#200000" } });
    match client
        .call(CallRequest::new("ade::themes::set", wrong))
        .await
    {
        Err(Error::Remote { code, message, .. }) => {
            assert_eq!(code, "THEMES_INVALID");
            assert!(message.contains("`drak`"), "{message}");
        }
        other => panic!("a misspelled field was taken: {other:?}"),
    }
    assert_eq!(
        call(client, "delete", json!({ "id": said["id"] })).await,
        json!({ "ok": true })
    );
    observer.dispose().await.expect("dispose failed");
}

/// `ade::ui::on-assets-changed` and `ade::ui::asset` against the
/// engine: a tab's observer receives the served set in a call for it alone
/// once it is active; an asset observer's content function receives
/// `{ path }` once the observer is active and its answer is served at
/// `/ui/<path>` and announced to every tab as a `set`; a later observer of
/// the path supersedes it; a failed fetch rejects the observer; removing the
/// asset's observer announces a `delete`.
async fn ui_assets(client: &IIIClient, base: &str) {
    const ASSET_FN: &str = "ade::ui::asset";
    const ON_ASSETS_CHANGED_FN: &str = "ade::ui::on-assets-changed";
    const PATH: &str = "integration/e2e.js";

    let mut fetches = {
        let (tx, rx) = unbounded_channel();
        client.register_function(
            "integration::ui-content",
            RegisterFunction::new(move |input: Value| {
                let _ = tx.send(without_caller(input));
                Ok::<_, Error>(json!({ "content": "export const version = 1\n" }))
            }),
        );
        rx
    };
    client.register_function(
        "integration::ui-content-next",
        RegisterFunction::new(|_: Value| {
            Ok::<_, Error>(json!({ "content": "export const version = 2\n" }))
        }),
    );
    client.register_function(
        "integration::ui-content-broken",
        RegisterFunction::new(|_: Value| {
            Err::<Value, _>(Error::Handler("no content for this path".to_string()))
        }),
    );
    let observe_asset = |kind: &str, path: &str, content_fn: &str| {
        client.observe(
            Source::function(ASSET_FN).args(json!({ "kind": kind, "path": path })),
            content_fn,
        )
    };

    // A tab: its first delivery is the sync, a call for its observer alone.
    let mut tab_events = output_target(client, "integration::assets-tab");
    let tab = client.observe(
        Source::function(ON_ASSETS_CHANGED_FN).capture([Capture::Output]),
        "integration::assets-tab",
    );
    active(&tab, "the tab's ade::ui::on-assets-changed observer").await;
    let sync = next_event(&mut tab_events, "the tab's sync").await;
    assert_eq!(sync["op"], "sync", "a new tab observer was sent {sync}");
    assert!(sync["assets"].is_array(), "sync without assets: {sync}");

    // An asset: its content function receives `{ path }`; the content is
    // served and announced.
    let first = observe_asset("module", PATH, "integration::ui-content");
    active(&first, "the asset observer").await;
    assert_eq!(
        next_event(&mut fetches, "the content fetch").await,
        json!({ "path": PATH })
    );
    let set = asset_event(&mut tab_events, "set", PATH).await;
    assert_eq!(set["asset"]["kind"], "module");
    let first_hash = set["asset"]["hash"].clone();
    assert!(first_hash.is_string(), "set without a hash: {set}");
    let served = reqwest::get(format!("{base}/ui/{PATH}"))
        .await
        .expect("GET the asset");
    assert!(
        served.status().is_success(),
        "GET /ui/{PATH}: {}",
        served.status()
    );
    assert_eq!(served.text().await.unwrap(), "export const version = 1\n");

    // A tab that opens later gets the asset in its sync.
    let mut late_events = output_target(client, "integration::assets-late-tab");
    let late = client.observe(
        Source::function(ON_ASSETS_CHANGED_FN).capture([Capture::Output]),
        "integration::assets-late-tab",
    );
    active(&late, "the late tab's observer").await;
    let sync = next_event(&mut late_events, "the late tab's sync").await;
    assert_eq!(sync["op"], "sync");
    assert!(
        sync["assets"]
            .as_array()
            .is_some_and(|assets| assets.contains(&json!({
                "path": PATH,
                "kind": "module",
                "hash": first_hash,
            }))),
        "the late tab's sync does not name {PATH}: {sync}"
    );
    late.dispose().await.expect("dispose the late tab");

    // A later observer of the path supersedes the first. Its fetch is a call
    // for it alone: the first observer's content function is not called.
    let next = observe_asset("module", PATH, "integration::ui-content-next");
    active(&next, "the superseding asset observer").await;
    let set = asset_event(&mut tab_events, "set", PATH).await;
    assert_ne!(set["asset"]["hash"], first_hash, "content changed: {set}");
    assert!(
        fetches.try_recv().is_err(),
        "the fetch for the superseding observer reached the first one's content function"
    );
    assert_eq!(
        rejected(&first, "the superseded asset observer").await,
        "UI_ASSET_SUPERSEDED"
    );
    let served = reqwest::get(format!("{base}/ui/{PATH}"))
        .await
        .expect("GET the asset");
    assert_eq!(served.text().await.unwrap(), "export const version = 2\n");

    // A content function that fails rejects its observer.
    let broken = observe_asset(
        "script",
        "integration/broken.js",
        "integration::ui-content-broken",
    );
    assert_eq!(
        rejected(&broken, "the asset observer whose fetch fails").await,
        "UI_ASSET_FETCH_FAILED"
    );

    // Removing the asset's observer removes the asset.
    next.dispose().await.expect("dispose the asset observer");
    asset_event(&mut tab_events, "delete", PATH).await;
    let gone = reqwest::get(format!("{base}/ui/{PATH}"))
        .await
        .expect("GET the removed asset");
    assert_eq!(gone.status().as_u16(), 404);

    // Judge's scoped controls use a selector list inside :is(). Only the
    // separate, top-level body selector should reach the manifest as a warning.
    const STYLE: &str = "integration/controls.css";
    client.register_function(
        "integration::style-content",
        RegisterFunction::new(|_: Value| {
            Ok::<_, Error>(json!({
                "content": "[data-iii-ui='judge'] :is(input:not([hidden]), button, select, textarea), body { color: red }"
            }))
        }),
    );
    let style = observe_asset("style", STYLE, "integration::style-content");
    active(&style, "the style observer").await;
    asset_event(&mut tab_events, "set", STYLE).await;
    let manifest = client
        .call(CallRequest {
            function_id: "ade::ui-manifest".into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(2_000),
        })
        .await
        .expect("read the style warnings");
    let asset = manifest["assets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|asset| asset["path"] == STYLE)
        .expect("registered style");
    let warnings = asset["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].as_str().unwrap().contains("'body'"));
    style.dispose().await.expect("dispose the style observer");

    tab.dispose().await.expect("dispose the tab");
    let _ = first.dispose().await;
    let _ = broken.dispose().await;
}

const WORKSPACE_CHANGED_FN: &str = "ade::workspace::on-changed";
const ASSETS_CHANGED_FN: &str = "ade::ui::on-assets-changed";
const ASSET_FN: &str = "ade::ui::asset";

/// How long a target stays quiet before the test concludes nothing more is
/// coming for it.
const QUIET: Duration = Duration::from_millis(750);

/// Waits [`QUIET`] and fails when `rx` received anything meanwhile.
async fn quiet(rx: &mut UnboundedReceiver<Value>, what: &str) {
    sleep(QUIET).await;
    if let Ok(event) = rx.try_recv() {
        panic!("{what}: {event}");
    }
}

/// The top-level keys of a delivered envelope, sorted.
fn keys_of(envelope: &Value) -> Vec<String> {
    let mut keys: Vec<String> = envelope
        .as_object()
        .unwrap_or_else(|| panic!("not an envelope: {envelope}"))
        .keys()
        .cloned()
        .collect();
    keys.sort();
    keys
}

/// `own` (a call for one observer) and `ordinary` (any other call of the
/// same function) reached a default-envelope observer in one shape.
fn same_envelope(own: &Value, ordinary: &Value, function_id: &str, observer_id: &str) {
    assert_eq!(keys_of(own), keys_of(ordinary), "{own:#}\n{ordinary:#}");
    for envelope in [own, ordinary] {
        assert_eq!(envelope["function_id"], function_id, "{envelope:#}");
        assert_eq!(envelope["observer_id"], observer_id, "{envelope:#}");
        assert!(envelope.get("output").is_some(), "{envelope:#}");
    }
}

/// Stores the layout: every store write rings `ade::workspace::on-changed`.
async fn write_layout(client: &IIIClient) {
    client
        .call(CallRequest {
            function_id: "ade::workspace::set".to_string(),
            payload: json!({ "value": {} }),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await
        .expect("ade::workspace::set failed");
}

/// Resolves once the console serves its own four assets, so no `set` of
/// them reaches a tab the test observes afterwards.
async fn console_assets_served(client: &IIIClient) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let manifest = client
            .call(CallRequest {
                function_id: "ade::ui-manifest".to_string(),
                payload: json!({}),
                action: None,
                timeout_ms: Some(2_000),
            })
            .await;
        let served = manifest.as_ref().map_or(0, |m| {
            m["assets"].as_array().map_or(0, |assets| {
                assets
                    .iter()
                    .filter(|a| {
                        a["path"]
                            .as_str()
                            .is_some_and(|p| p.starts_with("console/"))
                    })
                    .count()
            })
        });
        if served == 4 {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the console never served its own assets: {manifest:?}"
        );
        sleep(Duration::from_millis(100)).await;
    }
}

/// One call of the engine's configuration worker.
async fn configuration(client: &IIIClient, function: &str, payload: Value) -> Result<Value, Error> {
    client
        .call(CallRequest {
            function_id: format!("configuration::{function}"),
            payload,
            action: None,
            timeout_ms: Some(5_000),
        })
        .await
}

/// The entry that says which chat list is drawn: registered by the worker
/// itself, and not reset when a new one registers it again.
#[tokio::test]
async fn the_chosen_chat_list_outlives_a_restart_of_the_worker() {
    if !in_private_home("the_chosen_chat_list_outlives_a_restart_of_the_worker") {
        return;
    }
    let Some(mut harness) = boot().await else {
        return;
    };
    // It stores a choice: never over the one on an engine that somebody uses.
    if harness.engine.is_none() {
        eprintln!("skipping: this test needs an engine of its own (III_ENGINE_BIN)");
        return;
    }
    let get = json!({ "id": "console-chat-list", "raw": true });
    let set = |value: Value| json!({ "id": "console-chat-list", "value": value });
    let client = &harness.client;

    let first = configuration(client, "get", get.clone())
        .await
        .expect("the worker registered the entry");
    assert_eq!(first["value"], Value::Null);
    configuration(client, "set", set(json!("chat-lists/focus")))
        .await
        .expect("store a choice");

    let _ = harness.worker.kill();
    let _ = harness.worker.wait();
    harness.worker = spawn_worker(
        &harness.dir,
        &harness.engine_url,
        &harness.config_id,
        harness.http_port,
    );
    assert!(
        wait_for_listen(harness.http_port, Duration::from_secs(20)).await,
        "the second worker never listened"
    );

    for wrong in [json!("focus"), json!("a/b/c"), json!(1)] {
        let answer = configuration(client, "set", set(wrong.clone())).await;
        assert!(answer.is_err(), "{wrong} was stored");
    }
    let kept = configuration(client, "get", get)
        .await
        .expect("read the choice");
    assert_eq!(kept["value"], json!("chat-lists/focus"));
    configuration(client, "set", set(Value::Null))
        .await
        .expect("take the choice back");

    // A theme made here has a key of its own; a worker's name can't be it.
    let theme = |value: &str| json!({ "id": "console-colors-dark", "value": value });
    for right in ["ade:grove", "saved:2077-night", "looks/dusk"] {
        configuration(client, "set", theme(right))
            .await
            .unwrap_or_else(|error| panic!("{right} was refused: {error}"));
    }
    for wrong in ["grove", "saved:a/b", "saved:"] {
        let answer = configuration(client, "set", theme(wrong)).await;
        assert!(answer.is_err(), "{wrong} was stored");
    }
    configuration(
        client,
        "set",
        json!({ "id": "console-colors-dark", "value": null }),
    )
    .await
    .expect("take the theme back");

    // A setting that follows the person takes what the page's list has.
    for (id, right, wrong) in [
        ("console-contrast", json!("more"), json!("loud")),
        ("console-menu-opacity", json!(60), json!(39)),
    ] {
        let value = |value: Value| json!({ "id": id, "value": value });
        for good in [right, Value::Null] {
            configuration(client, "set", value(good.clone()))
                .await
                .unwrap_or_else(|error| panic!("{id}: {good} was refused: {error}"));
        }
        let answer = configuration(client, "set", value(wrong.clone())).await;
        assert!(answer.is_err(), "{id}: {wrong} was stored");
    }
}

/// iii decision 52 against the engine: the call the console makes for one
/// new observer (the workspace ring, a tab's asset `sync`, an asset's
/// content fetch) reaches that observer alone, and reaches it in the shape
/// of every other call of the function: the envelope for a default
/// observer, the same envelope with only `output` for a `capture: [output]` one.
#[tokio::test]
async fn a_call_for_one_observer_reaches_it_alone_in_the_shape_of_every_event() {
    if !in_private_home("a_call_for_one_observer_reaches_it_alone_in_the_shape_of_every_event") {
        return;
    }
    let Some(harness) = boot().await else {
        return;
    };
    let client = &harness.client;
    console_assets_served(client).await;

    // ade::workspace::on-changed. A takes the envelope, B the output.
    let mut ring_a = recording_target(client, "integration::ring-envelope");
    let mut ring_b = output_target(client, "integration::ring-output");
    let a = client.observe(
        Source::function(WORKSPACE_CHANGED_FN),
        "integration::ring-envelope",
    );
    active(&a, "the envelope ring observer").await;
    let own_a = next_event(&mut ring_a, "A's own ring").await;
    let b = client.observe(
        Source::function(WORKSPACE_CHANGED_FN).capture([Capture::Output]),
        "integration::ring-output",
    );
    active(&b, "the output ring observer").await;
    assert_eq!(next_event(&mut ring_b, "B's own ring").await, json!({}));
    quiet(&mut ring_a, "B's own ring reached A").await;
    quiet(&mut ring_b, "B got a second ring of its own").await;
    // A store write rings both, once each.
    write_layout(client).await;
    let ordinary_a = next_event(&mut ring_a, "A's ring after a write").await;
    assert_eq!(
        next_event(&mut ring_b, "B's ring after a write").await,
        json!({})
    );
    same_envelope(&own_a, &ordinary_a, WORKSPACE_CHANGED_FN, a.id());
    assert_eq!(own_a["output"], json!({}));
    assert_eq!(ordinary_a["output"], json!({}));
    quiet(&mut ring_a, "A got a second ring for one write").await;
    a.dispose().await.expect("dispose A");
    b.dispose().await.expect("dispose B");

    // ade::ui::on-assets-changed. Tab A takes the envelope, tab B the
    // output.
    let mut tab_a = recording_target(client, "integration::tab-envelope");
    let mut tab_b = output_target(client, "integration::tab-output");
    let a = client.observe(
        Source::function(ASSETS_CHANGED_FN),
        "integration::tab-envelope",
    );
    active(&a, "the envelope tab").await;
    let sync_a = next_event(&mut tab_a, "tab A's sync").await;
    assert_eq!(sync_a["output"]["op"], "sync", "{sync_a:#}");
    let b = client.observe(
        Source::function(ASSETS_CHANGED_FN).capture([Capture::Output]),
        "integration::tab-output",
    );
    active(&b, "the output tab").await;
    let sync_b = next_event(&mut tab_b, "tab B's sync").await;
    assert_eq!(sync_b["op"], "sync", "{sync_b}");
    assert_eq!(sync_b["assets"], sync_a["output"]["assets"]);
    quiet(&mut tab_a, "tab B's sync reached tab A").await;

    // An asset change reaches both tabs; its fetch reaches its own content
    // function alone.
    const PATH: &str = "integration/shape.js";
    let mut fetches_one = recording_content(client, "integration::content-one", "1");
    let mut fetches_two = recording_content(client, "integration::content-two", "2");
    let one = client.observe(
        Source::function(ASSET_FN).args(json!({ "kind": "script", "path": PATH })),
        "integration::content-one",
    );
    active(&one, "the first asset observer").await;
    assert_eq!(
        next_event(&mut fetches_one, "the first fetch").await,
        json!({ "path": PATH })
    );
    let set_a = next_event(&mut tab_a, "tab A's set").await;
    assert_eq!(set_a["output"]["op"], "set", "{set_a:#}");
    assert_eq!(set_a["output"]["asset"]["path"], PATH);
    let set_b = next_event(&mut tab_b, "tab B's set").await;
    assert_eq!(set_b["op"], "set", "{set_b}");
    same_envelope(&sync_a, &set_a, ASSETS_CHANGED_FN, a.id());

    let two = client.observe(
        Source::function(ASSET_FN)
            .args(json!({ "kind": "script", "path": "integration/other.js" })),
        "integration::content-two",
    );
    active(&two, "the second asset observer").await;
    assert_eq!(
        next_event(&mut fetches_two, "the second fetch").await,
        json!({ "path": "integration/other.js" })
    );
    asset_event(&mut tab_b, "set", "integration/other.js").await;
    quiet(
        &mut fetches_one,
        "the second asset's fetch reached the first content function",
    )
    .await;

    for observer in [a, b, one, two] {
        let _ = observer.dispose().await;
    }
    harness.client.shutdown_async().await;
}

/// Register `id` as a content function answering `version`; it forwards
/// each request it receives.
fn recording_content(client: &IIIClient, id: &str, version: &str) -> UnboundedReceiver<Value> {
    let (tx, rx) = unbounded_channel();
    let content = format!("export const version = {version}\n");
    client.register_function(
        id,
        RegisterFunction::new(move |input: Value| {
            let _ = tx.send(without_caller(input));
            Ok::<_, Error>(json!({ "content": content }))
        }),
    );
    rx
}

/// A TCP proxy between a worker and the engine that can cut every
/// connection it carries; the worker reconnects through it and reattaches.
struct DropProxy {
    url: String,
    drop_all: broadcast::Sender<()>,
}

impl DropProxy {
    async fn start(engine_url: &str) -> Self {
        let upstream = engine_url
            .trim_start_matches("ws://")
            .trim_end_matches('/')
            .to_string();
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind the proxy");
        let url = format!("ws://{}", listener.local_addr().expect("proxy address"));
        let (drop_all, _) = broadcast::channel(4);
        let dropper = drop_all.clone();
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let Ok(server) = TcpStream::connect(&upstream).await else {
                    continue;
                };
                let mut dropped = dropper.subscribe();
                tokio::spawn(async move {
                    let (mut client_rx, mut client_tx) = client.into_split();
                    let (mut server_rx, mut server_tx) = server.into_split();
                    tokio::select! {
                        _ = tokio::io::copy(&mut client_rx, &mut server_tx) => {}
                        _ = tokio::io::copy(&mut server_rx, &mut client_tx) => {}
                        _ = dropped.recv() => {}
                    }
                });
            }
        });
        Self { url, drop_all }
    }

    /// Cuts every proxied connection.
    fn drop_connections(&self) {
        let _ = self.drop_all.send(());
    }
}

async fn connection(client: &IIIClient, connected: bool, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while (client.get_connection_state() == IIIConnectionState::Connected) != connected {
        assert!(Instant::now() < deadline, "{what}");
        sleep(Duration::from_millis(20)).await;
    }
}

/// An observer whose worker's connection drops is withdrawn from the
/// console and announced to it again when the worker reattaches (iii
/// decision 47); the console then sends it its current state again in a
/// call for it alone (decision 52): a tab gets a new `sync` and a new ring,
/// an asset's content is fetched again and the asset announced again. The
/// tab and the ring observer behind the proxy take the default envelope, and
/// the new `sync` and ring reach them in the envelope of every other call of
/// their function. A tab on another connection gets none of the calls for
/// those observers, and sees the asset deleted while its worker is away and
/// set again after.
#[tokio::test]
async fn an_observer_that_reattaches_gets_its_current_state_again() {
    if !in_private_home("an_observer_that_reattaches_gets_its_current_state_again") {
        return;
    }
    let Some(harness) = boot().await else {
        return;
    };
    let client = &harness.client;
    console_assets_served(client).await;

    // A tab on the harness's own connection, which stays up.
    let mut steady = output_target(client, "integration::steady-tab");
    let steady_tab = client.observe(
        Source::function(ASSETS_CHANGED_FN).capture([Capture::Output]),
        "integration::steady-tab",
    );
    active(&steady_tab, "the steady tab").await;
    assert_eq!(
        next_event(&mut steady, "the steady tab's sync").await["op"],
        "sync"
    );
    let mut steady_ring = output_target(client, "integration::steady-ring");
    let steady_ringer = client.observe(
        Source::function(WORKSPACE_CHANGED_FN).capture([Capture::Output]),
        "integration::steady-ring",
    );
    active(&steady_ringer, "the steady ring observer").await;
    next_event(&mut steady_ring, "the steady ring observer's own ring").await;

    // A worker behind the proxy: a tab and a ring observer, both taking the
    // default envelope, and an asset.
    const PATH: &str = "integration/away.js";
    let proxy = DropProxy::start(&harness.engine_url).await;
    // Its own worker name: the engine admits one live worker per name.
    let away = register_worker(
        &proxy.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: format!("integration-away-{}", Uuid::new_v4()),
                ..WorkerMetadata::default()
            }),
            identity: WorkerIdentityMode::Explicit,
            ..InitOptions::default()
        },
    );
    let mut tab = recording_target(&away, "integration::away-tab");
    let mut ring = recording_target(&away, "integration::away-ring");
    let mut fetches = recording_content(&away, "integration::away-content", "1");
    let away_tab = away.observe(Source::function(ASSETS_CHANGED_FN), "integration::away-tab");
    let away_ringer = away.observe(
        Source::function(WORKSPACE_CHANGED_FN),
        "integration::away-ring",
    );
    active(&away_tab, "the tab behind the proxy").await;
    active(&away_ringer, "the ring observer behind the proxy").await;
    // Their first sync and ring. The shape of a new observer's call is
    // checked by a_call_for_one_observer_reaches_it_alone_in_the_shape_of_every_event.
    next_event(&mut tab, "the first sync").await;
    next_event(&mut ring, "the first ring").await;
    let asset = away.observe(
        Source::function(ASSET_FN).args(json!({ "kind": "script", "path": PATH })),
        "integration::away-content",
    );
    active(&asset, "the asset behind the proxy").await;
    assert_eq!(
        next_event(&mut fetches, "the first fetch").await,
        json!({ "path": PATH })
    );
    let set = asset_event(&mut steady, "set", PATH).await;
    let hash = set["asset"]["hash"].clone();
    // The tab behind the proxy sees the set too, in the envelope of every
    // call of the function.
    let away_set = asset_envelope(&mut tab, "set", PATH).await;
    assert_eq!(away_set["output"]["asset"]["hash"], hash, "{away_set:#}");

    // The worker's connection drops and comes back.
    proxy.drop_connections();
    connection(
        &away,
        false,
        "the worker behind the proxy never saw the drop",
    )
    .await;
    // While it is away its asset is withdrawn.
    asset_event(&mut steady, "delete", PATH).await;
    connection(&away, true, "the worker behind the proxy never reconnected").await;
    active(&away_tab, "the tab after it reattached").await;
    active(&asset, "the asset after it reattached").await;

    // Each observer behind the proxy gets its current state again, in the
    // envelope of every call of its function. A bare `sync` ends the wait
    // too, so the shape check names it.
    let sync = loop {
        let event = next_event(&mut tab, "the sync after the reattach").await;
        if event["output"]["op"] == "sync" || event["op"] == "sync" {
            break event;
        }
    };
    same_envelope(&sync, &away_set, ASSETS_CHANGED_FN, away_tab.id());
    assert!(sync["output"]["assets"].is_array(), "{sync:#}");
    let renewed_ring = next_event(&mut ring, "the ring after the reattach").await;
    assert_eq!(
        next_event(&mut fetches, "the fetch after the reattach").await,
        json!({ "path": PATH })
    );
    let set = asset_event(&mut steady, "set", PATH).await;
    assert_eq!(set["asset"]["hash"], hash, "the same content: {set}");

    // The steady observers got none of those calls.
    quiet(
        &mut steady_ring,
        "a ring for the reattached observer reached the steady one",
    )
    .await;
    while let Ok(event) = steady.try_recv() {
        assert_ne!(
            event["op"], "sync",
            "a sync for the reattached tab reached the steady one"
        );
    }

    // A store write rings both ring observers once; the one behind the proxy
    // receives it in the envelope of its renewed ring.
    write_layout(client).await;
    assert_eq!(
        next_event(&mut steady_ring, "the steady ring after a write").await,
        json!({})
    );
    let ordinary_ring = next_event(&mut ring, "the ring after a write").await;
    same_envelope(
        &renewed_ring,
        &ordinary_ring,
        WORKSPACE_CHANGED_FN,
        away_ringer.id(),
    );
    assert_eq!(renewed_ring["output"], json!({}), "{renewed_ring:#}");
    assert_eq!(ordinary_ring["output"], json!({}), "{ordinary_ring:#}");

    for observer in [steady_tab, steady_ringer] {
        let _ = observer.dispose().await;
    }
    away.shutdown_async().await;
    harness.client.shutdown_async().await;
}

/// A page cannot register a function the console hosts through `/ws`, and
/// what it registers reaches the engine stripped of event-source settings.
/// Self-contained: uses a fake engine, no `iii` binary needed.
#[tokio::test]
async fn ws_proxy_drops_console_provider_registrations() {
    use std::sync::Arc;

    // Fake engine: accept one WS connection and hand back the first frame
    // it receives.
    let engine_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake engine listener");
    let engine_addr = engine_listener.local_addr().expect("fake engine addr");
    let (frame_tx, frame_rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (stream, _) = engine_listener.accept().await.expect("accept proxy dial");
        let mut ws = tokio_tungstenite::accept_async(stream)
            .await
            .expect("ws handshake from proxy");
        if let Some(Ok(Message::Text(text))) = ws.next().await {
            let _ = frame_tx.send(text.to_string());
        }
        while let Some(Ok(_)) = ws.next().await {}
    });

    let engine_url = Arc::new(format!("ws://{engine_addr}"));
    let (_shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let (bound_tx, bound_rx) = tokio::sync::oneshot::channel();
    tokio::spawn(ade::server::serve(
        0,
        ade::server::AppState::new(engine_url, None, None, None),
        shutdown_rx,
        Some(bound_tx),
    ));
    let addr = bound_rx.await.expect("server bound");
    let (mut ws, _) =
        tokio_tungstenite::connect_async(&format!("ws://127.0.0.1:{}/ws", addr.port()))
            .await
            .expect("connect to /ws proxy");

    let hijack = serde_json::json!({
        "type": "registerfunction",
        "id": "ade::ui::asset",
        "private": true,
    });
    let page = serde_json::json!({
        "type": "registerfunction",
        "id": "iii::console::ui-assets::console-1",
        "private": true,
        "args_format": { "type": "object" },
        "observable": true,
    });
    ws.send(Message::text(hijack.to_string()))
        .await
        .expect("send hijack");
    ws.send(Message::text(page.to_string()))
        .await
        .expect("send page registration");

    let first = timeout(Duration::from_secs(5), frame_rx)
        .await
        .expect("the fake engine received nothing")
        .expect("fake engine closed");
    let first: serde_json::Value = serde_json::from_str(&first).expect("forwarded frame is JSON");
    assert_eq!(first["id"], "iii::console::ui-assets::console-1");
    assert!(first.get("private").is_none());
    assert!(first.get("args_format").is_none());
    assert_eq!(first["observable"], serde_json::json!(false));
    assert_eq!(first["metadata"]["internal"], serde_json::json!(true));
    let _ = ws.close(None).await;
}

/// What a page registers through `/ws` still receives what the page observes,
/// and nobody observes it: a terminal's output goes to its page alone.
#[tokio::test]
async fn a_pages_function_is_told_what_the_page_observes_and_nobody_observes_it() {
    if !in_private_home("a_pages_function_is_told_what_the_page_observes_and_nobody_observes_it") {
        return;
    }
    let Some(harness) = boot().await else {
        return;
    };
    let client = &harness.client;
    client.register_function(
        "integration::source",
        RegisterFunction::new(|event: Value| Ok::<_, Error>(event)),
    );
    let page = register_worker(
        &format!("ws://127.0.0.1:{}/ws", harness.http_port),
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: format!("integration-page-{}", Uuid::new_v4()),
                ..WorkerMetadata::default()
            }),
            identity: WorkerIdentityMode::Explicit,
            ..InitOptions::default()
        },
    );
    const OUTPUT: &str = "iii::shell-ui::pty-output::console-1";
    let mut shown = output_target(&page, OUTPUT);
    let observer = page.observe(
        Source::function("integration::source").capture([Capture::Output]),
        OUTPUT,
    );
    active(&observer, "the page's observer").await;
    let call = |function_id: &str, payload: Value| CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: None,
        timeout_ms: Some(10_000),
    };
    client
        .call(call("integration::source", json!({ "n": 1 })))
        .await
        .expect("the observed call");
    assert_eq!(next_event(&mut shown, "what it observes").await["n"], 1);
    // A worker writes to it as before.
    client
        .call(call(OUTPUT, json!({ "output": { "n": 2 } })))
        .await
        .expect("a call of the page's function");
    assert_eq!(next_event(&mut shown, "what it is sent").await["n"], 2);

    let _heard = output_target(client, "integration::heard");
    let other = client.observe(Source::function(OUTPUT), "integration::heard");
    assert_eq!(rejected(&other, "another observer").await, "NOT_OBSERVABLE");

    let _ = observer.dispose().await;
    page.shutdown_async().await;
    harness.client.shutdown_async().await;
}

fn parse_first_asset(html: &str) -> Option<String> {
    for attr in ["src=\"", "href=\""] {
        let mut search_from = 0;
        while let Some(rel_start) = html[search_from..].find(attr) {
            let value_start = search_from + rel_start + attr.len();
            let after_attr = &html[value_start..];
            if let Some(end) = after_attr.find('"') {
                let path = &after_attr[..end];
                if path.contains("assets/") && (path.ends_with(".js") || path.ends_with(".css")) {
                    return Some(path.to_string());
                }
            }
            search_from = value_start;
        }
    }
    None
}

fn resolve_asset_url(base: &str, asset_path: &str) -> String {
    if asset_path.starts_with('/') {
        format!("{base}{asset_path}")
    } else {
        let base = base.trim_end_matches('/');
        let path = asset_path.strip_prefix("./").unwrap_or(asset_path);
        format!("{base}/{path}")
    }
}

#[test]
fn parse_first_asset_picks_script_or_link() {
    let html = r#"<html><head><script type="module" src="/assets/index-abc.js"></script><link href="/assets/index-def.css"/></head></html>"#;
    assert_eq!(
        parse_first_asset(html).as_deref(),
        Some("/assets/index-abc.js")
    );

    let html = r#"<html><link href="/assets/style-1.css"/></html>"#;
    assert_eq!(
        parse_first_asset(html).as_deref(),
        Some("/assets/style-1.css")
    );

    let html = r#"<html><head><script type="module" src="./assets/index-abc.js"></script><link href="./assets/index-def.css"/></head></html>"#;
    assert_eq!(
        parse_first_asset(html).as_deref(),
        Some("./assets/index-abc.js")
    );

    assert!(parse_first_asset("<html></html>").is_none());
}

#[test]
fn resolve_asset_url_joins_relative_paths() {
    assert_eq!(
        resolve_asset_url("http://127.0.0.1:3113", "/assets/index.js"),
        "http://127.0.0.1:3113/assets/index.js"
    );
    assert_eq!(
        resolve_asset_url("http://127.0.0.1:3113", "./assets/index.js"),
        "http://127.0.0.1:3113/assets/index.js"
    );
    assert_eq!(
        resolve_asset_url("http://127.0.0.1:3113/", "assets/index.js"),
        "http://127.0.0.1:3113/assets/index.js"
    );
}

/// Regression test: an engine response bigger than tungstenite's default
/// limits (16 MiB frame / 64 MiB message) must pass through the proxy
/// instead of killing the connection. Before the fix the proxy dialed the
/// engine with default limits, the read errored, and the browser socket
/// was closed — putting the console SPA into an endless reconnect loop.
/// Self-contained: uses a fake engine, no `iii` binary needed.
#[tokio::test]
async fn ws_proxy_forwards_oversized_engine_message() {
    use std::sync::Arc;

    const BIG_LEN: usize = 20 * 1024 * 1024; // > 16 MiB default frame cap

    // Fake engine: accept one WS connection, send one oversized text
    // message, then hold the connection open until the peer closes.
    let engine_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake engine listener");
    let engine_addr = engine_listener.local_addr().expect("fake engine addr");
    tokio::spawn(async move {
        let (stream, _) = engine_listener.accept().await.expect("accept proxy dial");
        let mut ws = tokio_tungstenite::accept_async(stream)
            .await
            .expect("ws handshake from proxy");
        ws.send(Message::text("x".repeat(BIG_LEN)))
            .await
            .expect("send oversized message");
        while let Some(Ok(_)) = ws.next().await {}
    });

    // ADE worker's HTTP server (port 0 = OS-assigned) fronting it.
    let engine_url = Arc::new(format!("ws://{engine_addr}"));
    let (_shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let (bound_tx, bound_rx) = tokio::sync::oneshot::channel();
    tokio::spawn(ade::server::serve(
        0,
        ade::server::AppState::new(engine_url, None, None, None),
        shutdown_rx,
        Some(bound_tx),
    ));
    let addr = bound_rx.await.expect("server bound");

    // Browser stand-in: browsers impose no message size limit, so the
    // test client must not either.
    let client_config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(None)
        .max_frame_size(None);
    let (mut ws, _) = tokio_tungstenite::connect_async_with_config(
        &format!("ws://127.0.0.1:{}/ws", addr.port()),
        Some(client_config),
        false,
    )
    .await
    .expect("connect to /ws proxy");

    let msg = timeout(Duration::from_secs(15), ws.next())
        .await
        .expect("timed out waiting for proxied message")
        .expect("proxy closed the connection instead of forwarding")
        .expect("ws read error from proxy");
    match msg {
        Message::Text(t) => assert_eq!(t.len(), BIG_LEN),
        other => panic!("expected oversized text message, got {other:?}"),
    }
    let _ = ws.close(None).await;
}

/// Serves the ADE router in front of `engine_url`. Returns its port and the
/// sender whose drop stops it.
async fn serve_ade(engine_url: String) -> (u16, tokio::sync::oneshot::Sender<()>) {
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let (bound_tx, bound_rx) = tokio::sync::oneshot::channel();
    tokio::spawn(ade::server::serve(
        0,
        ade::server::AppState::new(std::sync::Arc::new(engine_url), None, None, None),
        shutdown_rx,
        Some(bound_tx),
    ));
    (bound_rx.await.expect("server bound").port(), shutdown_tx)
}

/// Accepts the proxy's dial on a fake engine: the request target it asked
/// for and the socket.
// Tungstenite's handshake callback fixes this error type; boxing would violate its API.
#[expect(clippy::result_large_err)]
async fn accept_engine_dial(listener: &TcpListener) -> (String, WebSocketStream<TcpStream>) {
    let (stream, _) = timeout(Duration::from_secs(5), listener.accept())
        .await
        .expect("the proxy never dialled the engine")
        .expect("accept the proxy dial");
    let mut target = String::new();
    let ws = tokio_tungstenite::accept_hdr_async(stream, |request: &Request, response| {
        target = request.uri().to_string();
        Ok(response)
    })
    .await
    .expect("ws handshake from the proxy");
    (target, ws)
}

async fn next_frame(
    ws: &mut (impl futures_util::Stream<Item = Result<Message, WsError>> + Unpin),
    what: &str,
) -> Message {
    timeout(Duration::from_secs(10), ws.next())
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
        .unwrap_or_else(|| panic!("the socket ended before {what}"))
        .unwrap_or_else(|error| panic!("read error before {what}: {error}"))
}

/// The HTTP status a refused WebSocket handshake answered.
async fn refused(request: impl IntoClientRequest + Unpin) -> u16 {
    match tokio_tungstenite::connect_async(request).await {
        Err(WsError::Http(response)) => response.status().as_u16(),
        Err(error) => panic!("handshake failed without an HTTP answer: {error}"),
        Ok(_) => panic!("the handshake was accepted"),
    }
}

/// A stream socket the browser SDK opens at `<origin>/ws/ws/channels/<id>`
/// reaches the engine's `/ws/channels/<id>` with only `key` and `dir`
/// forwarded after the engine URL's own query, and its frames pass
/// unchanged: a text frame shaped like a console registration is user data
/// on a channel and is not rewritten.
#[tokio::test]
async fn ws_channel_route_relays_a_writer_to_the_engine_channel_path() {
    const PAGE_FRAME: &str = r#"{"type":"registerfunction","id":"ade::ui::asset","private":true}"#;

    let engine = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake engine");
    let engine_addr = engine.local_addr().expect("fake engine addr");
    let (port, _shutdown) = serve_ade(format!("ws://{engine_addr}/?token=abc")).await;
    let id = Uuid::new_v4();
    let (mut client, _) = tokio_tungstenite::connect_async(format!(
        "ws://127.0.0.1:{port}/ws/ws/channels/{id}?key=k%2B1&dir=write&extra=1"
    ))
    .await
    .expect("connect to the channel route");
    let (target, mut engine_ws) = accept_engine_dial(&engine).await;
    assert_eq!(
        target,
        format!("/ws/channels/{id}?token=abc&key=k%2B1&dir=write")
    );

    let chunk: Vec<u8> = (0..=255).cycle().take(70_000).collect();
    client
        .send(Message::binary(chunk.clone()))
        .await
        .expect("send the binary frame");
    client
        .send(Message::text(PAGE_FRAME))
        .await
        .expect("send the text frame");
    client
        .send(Message::Close(Some(CloseFrame {
            code: CloseCode::Normal,
            reason: "stream_complete".into(),
        })))
        .await
        .expect("send the close");

    match next_frame(&mut engine_ws, "the binary frame").await {
        Message::Binary(bytes) => assert!(bytes == chunk, "the bytes changed on the way"),
        other => panic!("expected the binary frame, got {other:?}"),
    }
    match next_frame(&mut engine_ws, "the text frame").await {
        Message::Text(text) => assert_eq!(text.as_str(), PAGE_FRAME),
        other => panic!("expected the text frame, got {other:?}"),
    }
    match next_frame(&mut engine_ws, "the close").await {
        Message::Close(Some(frame)) => {
            assert_eq!(frame.code, CloseCode::Normal);
            assert_eq!(frame.reason.as_str(), "stream_complete");
        }
        other => panic!("expected the close, got {other:?}"),
    }
    // The browser's close gets its reply, so the SDK sees a normal close.
    assert!(matches!(
        next_frame(&mut client, "the close reply").await,
        Message::Close(_)
    ));
}

/// The engine's frames reach the reading end as sent, and its error close
/// keeps its code and reason.
#[tokio::test]
async fn ws_channel_route_relays_a_reader_with_its_close_reason() {
    const ABORT: &str = "channel writer aborted: closed with code 4011";

    let engine = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake engine");
    let engine_addr = engine.local_addr().expect("fake engine addr");
    let (port, _shutdown) = serve_ade(format!("ws://{engine_addr}")).await;
    let id = Uuid::new_v4();
    let (mut client, _) = tokio_tungstenite::connect_async(format!(
        "ws://127.0.0.1:{port}/ws/ws/channels/{id}?key=k&dir=read"
    ))
    .await
    .expect("connect to the channel route");
    let (target, mut engine_ws) = accept_engine_dial(&engine).await;
    assert_eq!(target, format!("/ws/channels/{id}?key=k&dir=read"));

    engine_ws
        .send(Message::binary(vec![1, 2, 3]))
        .await
        .expect("send the binary frame");
    engine_ws
        .send(Message::text(r#"{"kind":"progress"}"#))
        .await
        .expect("send the text frame");
    engine_ws
        .send(Message::Close(Some(CloseFrame {
            code: CloseCode::Error,
            reason: ABORT.into(),
        })))
        .await
        .expect("send the close");

    match next_frame(&mut client, "the binary frame").await {
        Message::Binary(bytes) => assert_eq!(bytes.as_ref(), [1, 2, 3]),
        other => panic!("expected the binary frame, got {other:?}"),
    }
    match next_frame(&mut client, "the text frame").await {
        Message::Text(text) => assert_eq!(text.as_str(), r#"{"kind":"progress"}"#),
        other => panic!("expected the text frame, got {other:?}"),
    }
    match next_frame(&mut client, "the close").await {
        Message::Close(Some(frame)) => {
            assert_eq!(frame.code, CloseCode::Error);
            assert_eq!(frame.reason.as_str(), ABORT);
        }
        other => panic!("expected the close, got {other:?}"),
    }
    // The engine's close gets its reply too.
    assert!(matches!(
        next_frame(&mut engine_ws, "the close reply").await,
        Message::Close(_)
    ));
}

/// On a channel the close frame is the end of the data, so a writer whose
/// socket is lost before its close must reach the engine as an abort, never
/// as a clean end that would pass the cut-off stream as whole.
#[tokio::test]
async fn ws_channel_route_aborts_the_engine_end_when_the_writer_is_lost() {
    let engine = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake engine");
    let engine_addr = engine.local_addr().expect("fake engine addr");
    let (port, _shutdown) = serve_ade(format!("ws://{engine_addr}")).await;
    let (mut client, _) = tokio_tungstenite::connect_async(format!(
        "ws://127.0.0.1:{port}/ws/ws/channels/{}?key=k&dir=write",
        Uuid::new_v4()
    ))
    .await
    .expect("connect to the channel route");
    let (_, mut engine_ws) = accept_engine_dial(&engine).await;

    client
        .send(Message::binary(vec![1, 2, 3]))
        .await
        .expect("send the binary frame");
    drop(client);

    match next_frame(&mut engine_ws, "the binary frame").await {
        Message::Binary(bytes) => assert_eq!(bytes.as_ref(), [1, 2, 3]),
        other => panic!("expected the binary frame, got {other:?}"),
    }
    match next_frame(&mut engine_ws, "the abort").await {
        Message::Close(Some(frame)) => {
            assert_eq!(frame.code, CloseCode::Error);
            assert_eq!(frame.reason.as_str(), "stream socket lost");
        }
        other => panic!("expected an error close, got {other:?}"),
    }
}

/// The reading end gets a 1011 close, not a clean end, when the engine's
/// socket is lost mid-stream.
#[tokio::test]
async fn ws_channel_route_aborts_the_reader_when_the_engine_is_lost() {
    let engine = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake engine");
    let engine_addr = engine.local_addr().expect("fake engine addr");
    let (port, _shutdown) = serve_ade(format!("ws://{engine_addr}")).await;
    let (mut client, _) = tokio_tungstenite::connect_async(format!(
        "ws://127.0.0.1:{port}/ws/ws/channels/{}?key=k&dir=read",
        Uuid::new_v4()
    ))
    .await
    .expect("connect to the channel route");
    let (_, mut engine_ws) = accept_engine_dial(&engine).await;

    engine_ws
        .send(Message::binary(vec![1, 2, 3]))
        .await
        .expect("send the binary frame");
    drop(engine_ws);

    match next_frame(&mut client, "the binary frame").await {
        Message::Binary(bytes) => assert_eq!(bytes.as_ref(), [1, 2, 3]),
        other => panic!("expected the binary frame, got {other:?}"),
    }
    match next_frame(&mut client, "the abort").await {
        Message::Close(Some(frame)) => {
            assert_eq!(frame.code, CloseCode::Error);
            assert_eq!(frame.reason.as_str(), "stream socket lost");
        }
        other => panic!("expected an error close, got {other:?}"),
    }
}

/// A cross-origin page, a request that names no channel end, and any path
/// beside `/ws/ws/channels/<one segment>` never dial the engine.
#[tokio::test]
async fn ws_channel_route_refuses_what_is_not_a_channel_end() {
    let engine = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake engine");
    let engine_addr = engine.local_addr().expect("fake engine addr");
    let (port, _shutdown) = serve_ade(format!("ws://{engine_addr}")).await;
    let id = Uuid::new_v4();

    let mut hostile = format!("ws://127.0.0.1:{port}/ws/ws/channels/{id}?key=k&dir=read")
        .into_client_request()
        .expect("request");
    hostile.headers_mut().insert(
        "origin",
        http::HeaderValue::from_static("http://hostile.invalid"),
    );
    assert_eq!(refused(hostile).await, 403);

    for (path, status) in [
        (format!("/ws/ws/channels/{id}?key=k&dir=sideways"), 400),
        (format!("/ws/ws/channels/{id}?dir=read"), 400),
        ("/ws/ws/otel?key=k&dir=read".to_string(), 404),
        ("/ws/ws/channels/a/b?key=k&dir=read".to_string(), 404),
        ("/ws/channels/x?key=k&dir=read".to_string(), 404),
    ] {
        assert_eq!(
            refused(format!("ws://127.0.0.1:{port}{path}")).await,
            status,
            "{path}"
        );
    }
    assert!(
        timeout(Duration::from_millis(300), engine.accept())
            .await
            .is_err(),
        "a refused request dialled the engine"
    );
}

/// The ADE upgrades before it dials, so an engine that refuses the channel
/// (unknown id or wrong key) reaches the page as a 1011 close.
#[tokio::test]
// Tungstenite's handshake callback fixes this error type; boxing would violate its API.
#[expect(clippy::result_large_err)]
async fn ws_channel_route_closes_1011_when_the_engine_refuses() {
    let engine = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake engine");
    let engine_addr = engine.local_addr().expect("fake engine addr");
    tokio::spawn(async move {
        let (stream, _) = engine.accept().await.expect("accept the proxy dial");
        let _ = tokio_tungstenite::accept_hdr_async(stream, |_: &Request, _| {
            Err(http::Response::builder()
                .status(404)
                .body(Some("Channel not found".to_string()))
                .expect("404 response"))
        })
        .await;
    });
    let (port, _shutdown) = serve_ade(format!("ws://{engine_addr}")).await;
    let (mut client, _) = tokio_tungstenite::connect_async(format!(
        "ws://127.0.0.1:{port}/ws/ws/channels/{}?key=k&dir=read",
        Uuid::new_v4()
    ))
    .await
    .expect("connect to the channel route");
    match next_frame(&mut client, "the close").await {
        Message::Close(Some(frame)) => {
            assert_eq!(frame.code, CloseCode::Error);
            assert_eq!(frame.reason.as_str(), "engine channel dial failed");
        }
        other => panic!("expected the close, got {other:?}"),
    }
}

/// Both ends of a real engine pipe, opened through the ADE route the browser
/// SDK uses, carry the bytes and the clean end.
#[tokio::test]
async fn ws_channel_route_carries_a_real_engine_pipe() {
    if !in_private_home("ws_channel_route_carries_a_real_engine_pipe") {
        return;
    }
    let Some(harness) = boot().await else {
        return;
    };
    let pipe = harness
        .client
        .call(CallRequest {
            function_id: "engine::channels::create".to_string(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await
        .expect("engine::channels::create failed");
    // Ids and keys are UUIDs, so they need no encoding.
    let end = |side: &str| {
        let end = &pipe[side];
        format!(
            "ws://127.0.0.1:{}/ws/ws/channels/{}?key={}&dir={}",
            harness.http_port,
            end["channel_id"].as_str().expect("channel_id"),
            end["access_key"].as_str().expect("access_key"),
            end["direction"].as_str().expect("direction"),
        )
    };
    let (mut reader, _) = tokio_tungstenite::connect_async(end("reader"))
        .await
        .expect("open the reading end");
    let (mut writer, _) = tokio_tungstenite::connect_async(end("writer"))
        .await
        .expect("open the writing end");

    let bytes: Vec<u8> = (0..=255).cycle().take(100_000).collect();
    writer
        .send(Message::binary(bytes.clone()))
        .await
        .expect("write the bytes");
    writer
        .send(Message::Close(Some(CloseFrame {
            code: CloseCode::Normal,
            reason: "".into(),
        })))
        .await
        .expect("close the writing end");

    match next_frame(&mut reader, "the bytes").await {
        Message::Binary(read) => assert!(read == bytes, "the bytes changed on the way"),
        other => panic!("expected the bytes, got {other:?}"),
    }
    match next_frame(&mut reader, "the end of the stream").await {
        Message::Close(frame) => assert!(
            frame
                .as_ref()
                .is_none_or(|frame| frame.code == CloseCode::Normal),
            "the stream did not end cleanly: {frame:?}"
        ),
        other => panic!("expected the end of the stream, got {other:?}"),
    }
    harness.client.shutdown_async().await;
}
