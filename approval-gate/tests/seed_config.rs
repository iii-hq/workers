//! A `--config` seed that fails to parse or validate warns and boot goes
//! on with the stored configuration entry, as it always has. One that sets
//! `never`, `always_ask` or `policy` (in any case, with or without `-` and
//! `_`, and anywhere in a file that is not YAML) aborts boot instead:
//! skipping it would boot a gate without the floor or the policy it names.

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
                "failed to load seed config; relying on the stored configuration entry",
            ),
            "{name}: no warning"
        );
    }
}
