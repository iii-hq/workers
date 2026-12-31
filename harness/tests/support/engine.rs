//! An isolated engine process for tests that exercise the real bus.

use std::collections::BTreeSet;
use std::io::Read as _;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, InitOptions, register_worker};
use serde_json::json;

pub struct Engine {
    pub url: String,
    /// What it runs, for a test that calls its command line too.
    #[allow(dead_code)]
    pub binary: std::path::PathBuf,
    child: std::process::Child,
    _dir: tempfile::TempDir,
    /// Held while the engine runs on `III_TEST_ENGINE_PORT`: released after
    /// the child is killed, for the next test that wants the port.
    _port: Option<tokio::sync::OwnedMutexGuard<()>>,
}

/// One engine at a time on `III_TEST_ENGINE_PORT` in this test binary.
static EXPLICIT_PORT: OnceLock<Arc<tokio::sync::Mutex<()>>> = OnceLock::new();

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn worker_options(name: &str) -> InitOptions {
    InitOptions {
        metadata: Some(WorkerMetadata {
            name: name.to_string(),
            ..WorkerMetadata::default()
        }),
        ..InitOptions::default()
    }
}

/// No engine to test with: the test skips, except in CI, where a green run
/// must have run it (`ci.yml` installs one for the harness).
#[allow(dead_code)]
fn none(wanted: &str, found: &str) -> Option<std::path::PathBuf> {
    assert!(
        std::env::var("CI").as_deref() != Ok("true"),
        "CI=true and no {wanted} ({found}): set III_ENGINE_BIN to one"
    );
    None
}

#[allow(dead_code)]
pub async fn isolated_engine() -> Option<Engine> {
    isolated_engine_with("").await
}

/// An isolated engine whose config also carries `extra`, top-level YAML
/// such as an `observers:` section.
#[allow(dead_code)]
pub async fn isolated_engine_with(extra: &str) -> Option<Engine> {
    let binary = std::env::var_os("III_ENGINE_BIN")
        .map(|binary| {
            explicit_version("III_ENGINE_BIN", &binary);
            std::path::PathBuf::from(binary)
        })
        .or_else(|| {
            std::process::Command::new("iii")
                .arg("--version")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .ok()
                .filter(|status| status.success())
                .map(|_| std::path::PathBuf::from("iii"))
        })
        .or_else(|| none("iii engine", "no engine was found"))?;
    let explicit = std::env::var_os("III_ENGINE_BIN").is_some();
    start(binary, extra, false, explicit).await
}

/// The `(major, minor)` an engine binary's `--version` prints, if it runs.
#[allow(dead_code)]
fn version_of(binary: &std::ffi::OsStr) -> Option<(u64, u64)> {
    let output = std::process::Command::new(binary)
        .arg("--version")
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let text = String::from_utf8_lossy(&output.stdout);
    let version = text.split_whitespace().last()?;
    let mut parts = version.trim_start_matches('v').split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// The version of a binary a variable (`name`) names: one whose
/// `--version` does not run, or prints no version, fails the test.
#[allow(dead_code)]
fn explicit_version(name: &str, binary: &std::ffi::OsStr) -> (u64, u64) {
    version_of(binary).unwrap_or_else(|| {
        panic!("{name} ({binary:?}) is not an iii engine binary: its --version does not run or prints no version")
    })
}

/// An isolated engine of iii 0.28 or later: `III_ENGINE_BIN_028`, else
/// `III_ENGINE_BIN`, else `iiii` or `iii` on PATH, the first that runs and
/// is new enough. `None` without one (an `III_ENGINE_BIN` below 0.28
/// included), and the test skips (in CI it fails). A binary either variable names must run
/// `--version` and start (and `III_ENGINE_BIN_028` must be 0.28+): the
/// test fails rather than skip.
#[allow(dead_code)]
pub async fn isolated_engine_028() -> Option<Engine> {
    const NEW_ENOUGH: (u64, u64) = (0, 28);
    if let Some(binary) = std::env::var_os("III_ENGINE_BIN_028") {
        assert!(
            explicit_version("III_ENGINE_BIN_028", &binary) >= NEW_ENOUGH,
            "III_ENGINE_BIN_028 ({binary:?}) is not an iii 0.28+ engine binary"
        );
        return start(binary.into(), "", true, true).await;
    }
    let mut seen = Vec::new();
    if let Some(binary) = std::env::var_os("III_ENGINE_BIN") {
        let (major, minor) = explicit_version("III_ENGINE_BIN", &binary);
        if (major, minor) >= NEW_ENOUGH {
            return start(binary.into(), "", true, true).await;
        }
        seen.push(format!("III_ENGINE_BIN is {major}.{minor}"));
    }
    let binary = ["iiii", "iii"].into_iter().find(|binary| {
        let Some((major, minor)) = version_of(binary.as_ref()) else {
            return false;
        };
        seen.push(format!("{binary} on PATH is {major}.{minor}"));
        (major, minor) >= NEW_ENOUGH
    });
    // More than one was tried: say which, for whoever named an older one.
    if seen.len() > 1 {
        eprintln!("for an iii 0.28+ engine: {}", seen.join(", "));
    }
    let binary = binary.map(std::path::PathBuf::from).or_else(|| {
        let found = match seen.as_slice() {
            [] => "no engine was found".to_string(),
            seen => seen.join(", "),
        };
        none("iii 0.28+ engine", &found)
    })?;
    start(binary, "", true, false).await
}

/// A free port this test binary gave no other engine. Two tests that start at
/// once can be told the same one: then the first engine answers for the second
/// too, until that one's bind fails.
fn free_port() -> Option<u16> {
    static GIVEN: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());
    loop {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
        let port = listener.local_addr().ok()?.port();
        if GIVEN.lock().unwrap().insert(port) {
            return Some(port);
        }
    }
}

/// Start `binary` on `III_TEST_ENGINE_PORT`, else a free port. With
/// `own_home`, `HOME` is the engine's temporary directory, so the `iii ps`
/// marker it writes under `$HOME/.iii/run` stays out of the user's. An
/// `explicit` binary (one a variable named) that does not start fails the
/// test; any other answers `None`, and the test skips.
///
/// The engine is ready when its own process still runs and answers on the
/// port: an explicit port something else listens on is refused before the
/// start, so another engine there never stands in for this one.
async fn start(
    binary: std::path::PathBuf,
    extra: &str,
    own_home: bool,
    explicit: bool,
) -> Option<Engine> {
    let (port, port_guard) = match std::env::var("III_TEST_ENGINE_PORT")
        .ok()
        .and_then(|port| port.parse::<u16>().ok())
    {
        Some(port) => {
            let guard = EXPLICIT_PORT
                .get_or_init(Default::default)
                .clone()
                .lock_owned()
                .await;
            assert!(
                std::net::TcpListener::bind(("127.0.0.1", port)).is_ok(),
                "III_TEST_ENGINE_PORT {port} is in use: stop what listens there or pick another port"
            );
            (port, Some(guard))
        }
        None => (free_port()?, None),
    };
    let dir = tempfile::tempdir().ok()?;
    let config = dir.path().join("config.yaml");
    std::fs::write(
        &config,
        format!("workers:\n  - name: iii-worker-manager\n    config:\n      port: {port}\n{extra}"),
    )
    .ok()?;
    let mut command = std::process::Command::new(&binary);
    command
        .arg("--no-update-check")
        .arg("--config")
        .arg(&config)
        .current_dir(dir.path())
        .env("III_TELEMETRY_ENABLED", "false")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    if own_home {
        command.env("HOME", dir.path());
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) if explicit => panic!("the selected iii engine did not start: {error}"),
        Err(_) => return None,
    };
    let url = format!("ws://127.0.0.1:{port}");
    let probe = register_worker(&url, worker_options("probe"));
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        // An engine that exited (its bind failed, say) is not ready, whatever
        // answers on the port.
        if let Ok(Some(status)) = child.try_wait() {
            probe.shutdown_async().await;
            return give_up(
                child,
                explicit,
                &format!("exited before it was ready ({status})"),
            );
        }
        let answered = probe
            .call(CallRequest {
                function_id: "engine::workers::list".into(),
                payload: json!({}),
                action: None,
                timeout_ms: Some(500),
            })
            .await
            .is_ok();
        if answered && matches!(child.try_wait(), Ok(None)) {
            probe.shutdown_async().await;
            return Some(Engine {
                url,
                binary,
                child,
                _dir: dir,
                _port: port_guard,
            });
        }
        if Instant::now() >= deadline {
            probe.shutdown_async().await;
            return give_up(child, explicit, "did not become ready");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Stop an engine that did not become ready: fail the test for an
/// `explicit` one, with its stderr; else `None`, and the test skips.
fn give_up(mut child: std::process::Child, explicit: bool, why: &str) -> Option<Engine> {
    let _ = child.kill();
    let _ = child.wait();
    if explicit {
        let mut stderr = String::new();
        if let Some(mut pipe) = child.stderr.take() {
            let _ = pipe.read_to_string(&mut stderr);
        }
        panic!("the selected iii engine {why}: {stderr}");
    }
    None
}
