// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! R7 soak S1: the record of a build writer
//! (`~/.iii/sandbox/workers/.active-build-writer-<generation>`) whose adapter
//! was killed (`kill -9`) during the build. Only the writer's `Marker` drop
//! removed it, so every later sealed start of its key was S501.

use super::*;
use crate::worker_vm::mount_claims::ended::Identity;
use std::os::unix::process::ExitStatusExt;

/// The other adapter's part, in a child process of the same test.
const CHILD: &str = "III_TEST_BUILD_WRITER_CHILD";

/// Another adapter on the state folder of `root`, in a child process: it
/// claims a build of `key` into `out`, then dies as a `kill -9` of an adapter
/// does (no `Drop` runs), or waits until it is killed.
struct Adapter(std::process::Child);

impl Adapter {
    fn start(test: &str, root: &Path, key: &str, out: &Path, dies: bool) -> Self {
        let ready = root.join(format!("claimed-{key}"));
        let spec = [
            root.to_str().unwrap(),
            key,
            out.to_str().unwrap(),
            if dies { "dies" } else { "waits" },
        ]
        .join("\n");
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .env(CHILD, spec)
            .args([
                "--exact",
                &format!("{}::{test}", module_path!().split_once("::").unwrap().1),
                "--nocapture",
            ])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + HANG;
        while !ready.exists() {
            if let Some(status) = child.try_wait().unwrap() {
                // The claim is made before the signal file: a death after it.
                assert!(dies && ready.exists(), "the adapter ended first: {status}");
            }
            assert!(std::time::Instant::now() < deadline, "no claim");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Self(child)
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }

    /// The adapter is dead (SIGKILL) and reaped.
    fn killed(mut self) {
        let _ = self.0.kill();
        let status = self.0.wait().unwrap();
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
    }
}

impl Drop for Adapter {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// True in an `Adapter`'s process, after its part.
fn in_child() -> bool {
    let Ok(spec) = std::env::var(CHILD) else {
        return false;
    };
    let [root, key, out, mode] = spec.split('\n').collect::<Vec<_>>()[..] else {
        panic!("{spec}");
    };
    let root = Path::new(root);
    let vms = manager(root);
    let marker = build(&vms, "project", key, Path::new(out)).unwrap();
    std::fs::write(root.join(format!("claimed-{key}")), b"").unwrap();
    if mode == "dies" {
        // SAFETY: a signal to this process.
        unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
    }
    std::thread::sleep(2 * HANG);
    drop(marker);
    true
}

/// The build writer records in the state folder `base`.
fn writer_records(base: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(base)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(".active-build-writer-")
        })
        .collect()
}

/// A record of a writer of `key`, as an earlier release wrote it (`owner`
/// `None`), or with `owner`. Its file.
fn planted(base: &Path, key: &str, owner: Option<serde_json::Value>) -> PathBuf {
    let generation = uuid::Uuid::new_v4();
    let mut record = serde_json::json!({
        "version": 1,
        "vm": vm_id(key),
        "generation": generation,
        "start": null,
        "scopes": null,
    });
    if let Some(owner) = owner {
        record["owner"] = owner;
    }
    let path = base.join(format!(".active-build-writer-{generation}"));
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .unwrap()
        .write_all(&serde_json::to_vec(&record).unwrap())
        .unwrap();
    path
}

/// The soak case: an adapter killed during the first build of a sealed
/// worker leaves its writer record. The next sealed start of that key
/// releases it, and the record of a killed build of another key too.
#[test]
fn a_build_writer_killed_with_its_adapter_is_released() {
    if in_child() {
        return;
    }
    let (_t, root) = root();
    for dir in ["out", "other", "free"] {
        fixture::directory(root.join(dir));
    }
    let test = "a_build_writer_killed_with_its_adapter_is_released";
    Adapter::start(test, &root, "k", &root.join("out"), true).killed();
    Adapter::start(test, &root, "o", &root.join("other"), true).killed();
    let vms = manager(&root);
    assert_eq!(
        writer_records(&vms.base).len(),
        2,
        "the kills left no record"
    );
    let held = reserve(&vms, &root, "k", &root.join("free")).unwrap();
    assert_eq!(writer_records(&vms.base), Vec::<PathBuf>::new());
    drop(held);
}

/// A live writer is never released: the refusal names its adapter and its
/// record. Once that adapter is killed, the key starts.
#[test]
fn a_build_writer_is_kept_while_its_adapter_runs() {
    if in_child() {
        return;
    }
    let (_t, root) = root();
    for dir in ["out", "free"] {
        fixture::directory(root.join(dir));
    }
    let test = "a_build_writer_is_kept_while_its_adapter_runs";
    let adapter = Adapter::start(test, &root, "k", &root.join("out"), false);
    let vms = manager(&root);
    let records = writer_records(&vms.base);
    assert_eq!(records.len(), 1);
    let name = records[0].file_name().unwrap().to_str().unwrap().to_owned();
    let error = reserve(&vms, &root, "k", &root.join("free"))
        .err()
        .unwrap()
        .to_string();
    for part in [
        "state key already has a write generation".to_owned(),
        format!("the adapter process {} that holds it", adapter.pid()),
        format!("`~/.iii/sandbox/workers/{name}`"),
    ] {
        assert!(error.contains(&part), "{part}: {error}");
    }
    assert_eq!(writer_records(&vms.base), records);
    adapter.killed();
    drop(reserve(&vms, &root, "k", &root.join("free")).unwrap());
    assert_eq!(writer_records(&vms.base), Vec::<PathBuf>::new());
}

/// A record whose end cannot be proved stays, and the refusal names the file
/// to delete: one of an earlier release (no adapter in it), one of an
/// adapter on another machine. One of an earlier boot of this machine is
/// released.
#[test]
fn a_build_writer_not_proved_over_names_its_record() {
    let me = serde_json::to_value(Identity::of(std::process::id()).unwrap()).unwrap();
    let mut elsewhere = me.clone();
    elsewhere["machine"] = "another machine".into();
    elsewhere["boot"] = "another boot".into();
    for (owner, why) in [
        (None, "the record names no adapter"),
        (Some(elsewhere), "its adapter process cannot be checked"),
    ] {
        let (_t, root) = root();
        fixture::directory(root.join("free"));
        let vms = manager(&root);
        let record = planted(&vms.base, "k", owner);
        let error = reserve(&vms, &root, "k", &root.join("free"))
            .err()
            .unwrap()
            .to_string();
        let delete = format!(
            "delete `~/.iii/sandbox/workers/{}`",
            record.file_name().unwrap().to_str().unwrap()
        );
        assert!(
            error.contains("state key already has a write generation: ")
                && error.contains(why)
                && error.contains(&delete),
            "{error}"
        );
        assert!(record.exists());
    }
    if me["machine"].is_null() {
        return;
    }
    let mut rebooted = me;
    rebooted["boot"] = "an earlier boot".into();
    let (_t, root) = root();
    fixture::directory(root.join("free"));
    let vms = manager(&root);
    let record = planted(&vms.base, "k", Some(rebooted));
    drop(reserve(&vms, &root, "k", &root.join("free")).unwrap());
    assert!(!record.exists());
}

/// The record names its adapter from the moment it appears: the record of
/// this process's build has this process in it, and no other entry is left.
#[test]
fn a_build_writer_record_names_its_adapter() {
    let (_t, root) = root();
    fixture::directory(root.join("out"));
    let vms = manager(&root);
    let entries = || -> HashSet<_> {
        std::fs::read_dir(&vms.base)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect()
    };
    let before = entries();
    let marker = build(&vms, "project", "k", &root.join("out")).unwrap();
    let records = writer_records(&vms.base);
    assert_eq!(records.len(), 1);
    let record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&records[0]).unwrap()).unwrap();
    assert_eq!(
        record["owner"],
        serde_json::to_value(Identity::of(std::process::id()).unwrap()).unwrap()
    );
    // Only the writer's record and the VM's folder (its build record).
    let name = records[0].file_name().unwrap().to_str().unwrap().to_owned();
    let added: HashSet<_> = entries().difference(&before).cloned().collect();
    assert!(
        added.contains(&name) && added.iter().all(|e| *e == name || *e == vm_id("k")),
        "{added:?}"
    );
    drop(marker);
    assert_eq!(writer_records(&vms.base), Vec::<PathBuf>::new());
}
