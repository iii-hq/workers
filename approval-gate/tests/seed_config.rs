//! A `--config` seed that fails to load (unreadable, unparsable, invalid)
//! warns before it connects; once connected, boot goes on only when a
//! configuration entry is already stored (a restart), and aborts on a first
//! boot, which would otherwise seed the built-in defaults instead of the
//! floor or policy the file was for.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// A temp directory of seed files, removed when dropped.
struct SeedDir(PathBuf);

impl SeedDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("approval-gate-seed-{test}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self, name: &str, yaml: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, yaml).unwrap();
        path
    }
}

impl Drop for SeedDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Starts the binary against an address nothing listens on.
fn start_with_seed(path: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_approval-gate"))
        .arg("--config")
        .arg(path)
        .args(["--url", "ws://127.0.0.1:9"])
        .env("NO_COLOR", "1")
        .env("RUST_LOG", "info")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start approval-gate")
}

/// Reads the log (stdout) until a line contains `needle`, then kills the
/// process.
fn warns(path: &Path, needle: &str) -> bool {
    let mut child = start_with_seed(path);
    let log = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(log).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut seen = false;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(line) if line.contains(needle) => {
                seen = true;
                break;
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    drop(rx);
    let _ = reader.join();
    seen
}

#[test]
fn a_bad_seed_warns_before_it_connects() {
    let dir = SeedDir::new("lenient");
    for (name, yaml) in [
        ("typo.yaml", "nevr:\n  - shell::*\n"),
        ("mode.yaml", "default_mode: 42\n"),
        ("broken.json", "{ \"default_mode\": \"auto\" // c\n}\n"),
        // The README's JSONC block: not YAML, though it asks for a floor.
        (
            "never.jsonc",
            "{\n  \"never\": [\"*/shell::exec\"], // in every mode\n}\n",
        ),
    ] {
        assert!(
            warns(
                &dir.file(name, yaml),
                "failed to load seed config; booting only if a configuration entry is already stored",
            ),
            "{name}: no warning"
        );
    }
}

/// Runs the binary against `url`, with `--config` when given, until it is
/// ready (`Ok(log)`) or exits (`Err(output)`), within 20 s. Kills it if it
/// is still running.
fn boot_against(url: &str, seed: Option<&Path>) -> Result<String, String> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_approval-gate"));
    if let Some(seed) = seed {
        command.arg("--config").arg(seed);
    }
    let mut child = command
        .args(["--url", url])
        .env("NO_COLOR", "1")
        .env("RUST_LOG", "info")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start approval-gate");
    let log = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(log).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut lines = String::new();
    let mut ready = false;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left.min(Duration::from_millis(50))) {
            Ok(line) => {
                ready |= line.contains("approval-gate ready");
                lines.push_str(&line);
                lines.push('\n');
                if ready {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if child.try_wait().unwrap().is_some() {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let _ = child.kill();
    let output = child.wait_with_output().unwrap();
    drop(rx);
    let _ = reader.join();
    if ready {
        Ok(lines)
    } else {
        Err(format!(
            "{lines}{}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// A restart right after a first boot: until the engine has seen the first
/// connection close it refuses the worker's name, so boot again while it
/// still says so, for up to 10 s.
fn restart_against(url: &str, seed: &Path) -> Result<String, String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match boot_against(url, Some(seed)) {
            Err(output)
                if output.contains("WORKER_NAMESPACE_CONFLICT") && Instant::now() < deadline => {}
            result => return result,
        }
    }
}

/// Seeds that fail to load: a path that cannot be read, a file that does
/// not validate, and one that asks for a floor but is not YAML.
fn failing_seeds(dir: &SeedDir) -> [PathBuf; 3] {
    [
        dir.0.join("missing.yaml"),
        dir.file("mode.yaml", "default_mode: 42\n"),
        dir.file(
            "never.jsonc",
            "{\n  \"never\": [\"*/shell::exec\"], // in every mode\n}\n",
        ),
    ]
}

/// On a first boot nothing is stored, so registering would seed the built-in
/// defaults instead of the floor or policy the file was for: boot aborts.
#[tokio::test(flavor = "multi_thread")]
async fn a_seed_that_fails_to_load_aborts_a_first_boot() {
    let dir = SeedDir::new("first-boot");
    for seed in failing_seeds(&dir) {
        let Some(engine) = approval_gate::testkit::require_engine().await else {
            return;
        };
        let url = engine.url.clone();
        let result = tokio::task::spawn_blocking(move || boot_against(&url, Some(&seed)))
            .await
            .unwrap();
        let Err(output) = result else {
            panic!("booted on the built-in defaults with a seed that did not load");
        };
        assert!(
            output.contains("no approval-gate configuration entry is stored yet"),
            "{output}"
        );
    }
}

/// On a restart the stored entry is authoritative: a seed that fails to load
/// is skipped with a warning, and the gate boots on what is stored.
#[tokio::test(flavor = "multi_thread")]
async fn a_seed_that_fails_to_load_keeps_the_stored_entry_on_a_restart() {
    let dir = SeedDir::new("restart");
    for seed in failing_seeds(&dir) {
        let Some(engine) = approval_gate::testkit::require_engine().await else {
            return;
        };
        let url = engine.url.clone();
        let result = tokio::task::spawn_blocking(move || {
            boot_against(&url, None).expect("a first boot without --config stores the defaults");
            restart_against(&url, &seed)
        })
        .await
        .unwrap();
        let log =
            result.unwrap_or_else(|output| panic!("did not boot on the stored entry: {output}"));
        assert!(
            log.contains("seed config skipped; the stored configuration entry stays"),
            "{log}"
        );
    }
}

/// On a restart the stored entry wins over a seed that loads too; when the
/// seed asks for a floor the stored entry does not have, the gate says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_says_when_a_seed_floor_was_not_applied() {
    let dir = SeedDir::new("restart-floor");
    let plain = dir.file("plain.yaml", "default_mode: manual\n");
    let floored = dir.file("floored.yaml", "never:\n  - shell::*\n");
    let Some(engine) = approval_gate::testkit::require_engine().await else {
        return;
    };
    let url = engine.url.clone();
    let log = tokio::task::spawn_blocking(move || {
        let first = boot_against(&url, Some(&plain)).expect("a first boot stores the plain seed");
        assert!(!first.contains("were not applied"), "{first}");
        let same = restart_against(&url, &plain).expect("a restart with the same seed boots");
        assert!(!same.contains("were not applied"), "{same}");
        restart_against(&url, &floored)
    })
    .await
    .unwrap()
    .unwrap_or_else(|output| panic!("did not boot on the stored entry: {output}"));
    assert!(log.contains("were not applied"), "{log}");
}
