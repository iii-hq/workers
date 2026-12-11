//! A `--config` seed that sets `never`, `always_ask` or `policy` (in any
//! case, with or without `-` and `_`, and anywhere in a file that is not
//! YAML) and fails to load aborts boot before it connects: skipping it would
//! boot a gate without the floor or the policy it names. Any other seed that
//! fails to load (unreadable, unparsable, invalid) warns; once connected,
//! boot goes on only when a configuration entry is already stored (a
//! restart), and aborts on a first boot, which would otherwise seed the
//! built-in defaults.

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

/// A seed refusal must end the process before it connects.
fn exits_with_seed(path: &Path) -> std::process::Output {
    let mut child = start_with_seed(path);
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if child.try_wait().unwrap().is_some() {
            return child.wait_with_output().unwrap();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.kill().unwrap();
    let _ = child.wait();
    panic!("approval-gate kept booting with a seed it should refuse");
}

/// Reads the log (stdout) until a line contains `needle`, then kills the
/// process.
/// Only the lenient path logs the warning: a refused seed ends boot with an
/// error and logs nothing of it.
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
fn a_bad_seed_that_names_a_floor_or_policy_aborts_boot() {
    let dir = SeedDir::new("strict");
    for (name, yaml) in [
        ("never.yaml", "never:\n  - \"*/shell::exec\"\n"),
        ("always_ask.yaml", "always_ask:\n  - \"!shell::*\"\n"),
        (
            "policy.yaml",
            "policy:\n  function_id: approval::evaluate\n",
        ),
        // A different field is wrong, but the seed still asks for a floor.
        (
            "never_and_typo.yaml",
            "never:\n  - secrets::*\ndefault_mod: auto\n",
        ),
        // Another spelling of a floor key is no field of the entry, but it
        // still asks for a floor.
        ("always-ask.yaml", "always-ask:\n  - mail::send\n"),
        ("alwaysAsk.yaml", "alwaysAsk: 7\n"),
        ("Never.yaml", "Never:\n  - shell::*\n"),
        // Not YAML: the README's JSONC block, and a leading BOM.
        (
            "never.jsonc",
            "{\n  \"never\": [\"*/shell::exec\"], // in every mode\n}\n",
        ),
        ("bom.yaml", "\u{feff}never:\n  - \"!shell::*\"\n"),
    ] {
        let output = exits_with_seed(&dir.file(name, yaml));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{name}: {stderr}");
        assert!(
            stderr.contains("loading the seed config"),
            "{name}: {stderr}"
        );
    }
}

#[test]
fn a_bad_seed_without_a_floor_or_policy_only_warns() {
    let dir = SeedDir::new("lenient");
    for (name, yaml) in [
        // Only `never`, `always_ask` and `policy`, in any case and with or
        // without `-` / `_`, name the floor or the policy; a misspelt key
        // is one more unknown field.
        ("typo.yaml", "nevr:\n  - shell::*\n"),
        ("mode.yaml", "default_mode: 42\n"),
        ("broken.json", "{ \"default_mode\": \"auto\" // c\n}\n"),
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

/// The seeds that fail to load without naming a floor or a policy: a path
/// that cannot be read, and a file that does not validate.
fn failing_seeds(dir: &SeedDir) -> [PathBuf; 2] {
    [
        dir.0.join("missing.yaml"),
        dir.file("mode.yaml", "default_mode: 42\n"),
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
            boot_against(&url, Some(&seed))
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
