// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! R7 soak S1: the record of a build writer
//! (`~/.iii/sandbox/workers/.active-build-writer-<generation>`) whose adapter
//! was killed (`kill -9`) during the build. Only the writer's `Marker` drop
//! removed it, so every later sealed start of its key was S501.

use super::*;
use crate::worker_vm::mount_claims::ended::{Identity, Life};
use std::os::unix::process::ExitStatusExt;

/// The other adapter's part, in a child process of the same test.
const CHILD: &str = "III_TEST_BUILD_WRITER_CHILD";
const WRITER: &str = ".active-build-writer-";
const OWNER: &str = ".active-build-owner-";
const PROCESS: &str = ".active-build-child-";

/// What the other adapter does after its claim.
#[derive(Clone, Copy)]
enum Then {
    /// Dies as a `kill -9` of an adapter: no `Drop` runs.
    Dies,
    /// Waits until it is killed.
    Waits,
    /// Spawns its build process (a `sleep`), then dies.
    SpawnsThenDies,
}

/// Another adapter on the state folder of `root`, in a child process: it
/// claims a build of `key` into `out`, then does `then`.
struct Adapter(std::process::Child);

impl Adapter {
    /// Started; returns once its claim is made, with what it wrote in its
    /// signal file (the pid of its build process).
    fn start(test: &str, root: &Path, key: &str, out: &Path, then: Then) -> (Self, String) {
        let ready = root.join(format!("claimed-{key}"));
        let mode = match then {
            Then::Dies => "dies",
            Then::Waits => "waits",
            Then::SpawnsThenDies => "spawns",
        };
        let spec = [root.to_str().unwrap(), key, out.to_str().unwrap(), mode].join("\n");
        let adapter = Self(
            std::process::Command::new(std::env::current_exe().unwrap())
                .env(CHILD, spec)
                .args([
                    "--exact",
                    &format!("{}::{test}", module_path!().split_once("::").unwrap().1),
                    "--nocapture",
                ])
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = std::time::Instant::now() + HANG;
        // The signal file is written whole (a rename) after the claim.
        while !ready.exists() {
            assert!(std::time::Instant::now() < deadline, "no claim");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let said = std::fs::read_to_string(&ready).unwrap();
        (adapter, said)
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

/// A process this test did not spawn itself (a build process left by a
/// killed adapter): killed when dropped.
struct Stray(i32);

impl Drop for Stray {
    /// Returns once it is dead: gone, or a zombie its new parent did not
    /// reap yet.
    fn drop(&mut self) {
        // SAFETY: a signal to a process of this test.
        unsafe { libc::kill(self.0, libc::SIGKILL) };
        let deadline = std::time::Instant::now() + HANG;
        while Identity::of(self.0 as u32).is_ok_and(|who| who.life() != Life::Gone)
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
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
    let mut said = String::new();
    if mode == "spawns" {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _in = rt.enter();
        let mut cmd = Command::new("sleep");
        cmd.arg("60");
        let process = spawn_build_child(&mut cmd, &marker).unwrap();
        said = process.id().unwrap().to_string();
        std::mem::forget(process);
    }
    let signal = root.join(format!("claimed-{key}.part"));
    std::fs::write(&signal, said).unwrap();
    std::fs::rename(&signal, root.join(format!("claimed-{key}"))).unwrap();
    if mode != "waits" {
        // SAFETY: a signal to this process.
        unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
    }
    std::thread::sleep(2 * HANG);
    drop(marker);
    true
}

/// The entries of the state folder `base` whose names start with `prefix`.
fn named(base: &Path, prefix: &str) -> Vec<PathBuf> {
    let mut found: Vec<_> = std::fs::read_dir(base)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_str().unwrap().starts_with(prefix))
        .collect();
    found.sort();
    found
}

fn writer_records(base: &Path) -> Vec<PathBuf> {
    named(base, WRITER)
}

/// A process that ran: its identity, taken while it ran.
fn ended() -> serde_json::Value {
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let who = Identity::of(child.id()).unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    serde_json::to_value(who).unwrap()
}

/// A record of a writer of `key` with no footprint, with its adapter's
/// record beside it holding `owner`; with `None`, as an earlier release
/// left it. The writer's record.
fn planted(base: &Path, key: &str, owner: Option<serde_json::Value>) -> PathBuf {
    let generation = uuid::Uuid::new_v4();
    let record = serde_json::json!({
        "version": 1,
        "vm": vm_id(key),
        "generation": generation,
        "start": null,
        "scopes": null,
    });
    let path = base.join(format!("{WRITER}{generation}"));
    private_record(&path, &serde_json::to_vec(&record).unwrap());
    if let Some(owner) = owner {
        beside(&path, OWNER, &serde_json::to_vec(&owner).unwrap());
    }
    path
}

/// The record named `prefix` beside the writer record `writer`, with
/// `data` in it.
fn beside(writer: &Path, prefix: &str, data: &[u8]) -> PathBuf {
    let name = writer.file_name().unwrap().to_str().unwrap();
    let path = writer.with_file_name(name.replace(WRITER, prefix));
    private_record(&path, data);
    path
}

/// The build process record beside the writer record `writer`.
fn process_record(writer: &Path, data: &[u8]) -> PathBuf {
    beside(writer, PROCESS, data)
}

fn private_record(path: &Path, data: &[u8]) {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap()
        .write_all(data)
        .unwrap();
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
    Adapter::start(test, &root, "k", &root.join("out"), Then::Dies)
        .0
        .killed();
    Adapter::start(test, &root, "o", &root.join("other"), Then::Dies)
        .0
        .killed();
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
    let (adapter, _) = Adapter::start(test, &root, "k", &root.join("out"), Then::Waits);
    let vms = manager(&root);
    let records = writer_records(&vms.base);
    assert_eq!(records.len(), 1);
    let name = records[0].file_name().unwrap().to_str().unwrap().to_owned();
    let error = reserve(&vms, &root, "k", &root.join("free"))
        .err()
        .unwrap()
        .to_string();
    let part = format!(
        "state key already has a write generation: the adapter process {} that holds \
         `~/.iii/sandbox/workers/{name}` for a build still runs",
        adapter.pid()
    );
    assert!(error.contains(&part), "{error}");
    assert_eq!(writer_records(&vms.base), records);
    adapter.killed();
    drop(reserve(&vms, &root, "k", &root.join("free")).unwrap());
    assert_eq!(writer_records(&vms.base), Vec::<PathBuf>::new());
}

/// Review: the build process (its build VM or jail) can outlive a killed
/// adapter a moment. The writer record is kept while it runs, and released
/// with its process record once it is gone.
#[test]
fn a_build_writer_is_kept_while_its_build_process_runs() {
    if in_child() {
        return;
    }
    let (_t, root) = root();
    for dir in ["out", "free"] {
        fixture::directory(root.join(dir));
    }
    let test = "a_build_writer_is_kept_while_its_build_process_runs";
    let (adapter, said) = Adapter::start(test, &root, "k", &root.join("out"), Then::SpawnsThenDies);
    adapter.killed();
    let process: i32 = said.parse().unwrap();
    let stray = Stray(process);
    let vms = manager(&root);
    let error = reserve(&vms, &root, "k", &root.join("free"))
        .err()
        .unwrap()
        .to_string();
    let part = format!("a process of the build that holds `~/.iii/sandbox/workers/{WRITER}");
    assert!(
        error.contains(&part) && error.contains(&format!("(pid {process}) still runs")),
        "{error}"
    );
    assert_eq!(writer_records(&vms.base).len(), 1);
    assert_eq!(named(&vms.base, PROCESS).len(), 1);
    drop(stray);
    // Reparented: the init reaps it; a zombie counts as gone.
    drop(reserve(&vms, &root, "k", &root.join("free")).unwrap());
    assert_eq!(writer_records(&vms.base), Vec::<PathBuf>::new());
    assert_eq!(named(&vms.base, PROCESS), Vec::<PathBuf>::new());
}

/// A record whose end cannot be proved stays, and the refusal names the file
/// to delete: one of an earlier release (no adapter beside it), one whose
/// adapter record is empty, one of an adapter on another machine, one whose
/// build process was not recorded (a kill around its spawn). One of an
/// earlier boot of this machine is released, with its adapter's record.
#[test]
fn a_build_writer_not_proved_over_names_its_record() {
    let me = serde_json::to_value(Identity::of(std::process::id()).unwrap()).unwrap();
    let mut elsewhere = me.clone();
    elsewhere["machine"] = "another machine".into();
    elsewhere["boot"] = "another boot".into();
    for (owner, empty, why) in [
        (None, None, "no adapter is recorded for it"),
        (None, Some(OWNER), "the record of its adapter is incomplete"),
        (
            Some(elsewhere),
            None,
            "its adapter process cannot be checked",
        ),
        (
            Some(ended()),
            Some(PROCESS),
            "its build process was not recorded",
        ),
    ] {
        let (_t, root) = root();
        fixture::directory(root.join("free"));
        let vms = manager(&root);
        let record = planted(&vms.base, "k", owner);
        let process = empty.map(|prefix| beside(&record, prefix, b""));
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
        assert!(process.is_none_or(|p| p.exists()));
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
    assert_eq!(named(&vms.base, OWNER), Vec::<PathBuf>::new());
}

/// A writer of another key that cannot be proved over, with an unproved
/// footprint, refuses a sealed start with writes: the refusal names its
/// record, not only "unproved writer footprint".
#[test]
fn an_unproved_writer_of_another_key_names_its_record() {
    let (_t, root) = root();
    fixture::directory(root.join("free"));
    let vms = manager(&root);
    let record = planted(&vms.base, "other", None);
    let error = reserve(&vms, &root, "k", &root.join("free"))
        .err()
        .unwrap()
        .to_string();
    let delete = format!(
        "delete `~/.iii/sandbox/workers/{}`",
        record.file_name().unwrap().to_str().unwrap()
    );
    assert!(
        error.contains("unproved writer footprint: ") && error.contains(&delete),
        "{error}"
    );
    assert!(record.exists());
}

/// A dead build process with a dead adapter: the writer's record goes, with
/// the records beside it. An adapter or process record whose writer record
/// is gone goes too. A live writer of another key in this process stays,
/// with its adapter's record.
#[test]
fn a_sealed_start_releases_only_what_is_over() {
    let (_t, root) = root();
    for dir in ["out", "free"] {
        fixture::directory(root.join(dir));
    }
    let vms = manager(&root);
    let live = build(&vms, "project", "other", &root.join("out")).unwrap();
    let mine = (writer_records(&vms.base), named(&vms.base, OWNER));
    assert_eq!(mine.1.len(), 1);
    let record = planted(&vms.base, "k", Some(ended()));
    let process = process_record(&record, &serde_json::to_vec(&ended()).unwrap());
    let gone = vms.base.join(format!("{WRITER}gone"));
    let orphans = [beside(&gone, PROCESS, b""), beside(&gone, OWNER, b"")];
    drop(reserve(&vms, &root, "k", &root.join("free")).unwrap());
    assert!(!record.exists() && !process.exists());
    assert!(orphans.iter().all(|o| !o.exists()));
    assert_eq!((writer_records(&vms.base), named(&vms.base, OWNER)), mine);
    drop(live);
    assert_eq!(writer_records(&vms.base), Vec::<PathBuf>::new());
    assert_eq!(named(&vms.base, OWNER), Vec::<PathBuf>::new());
}

/// The adapter is recorded from the moment the writer's record appears: the
/// record beside that of this process's build holds this process, and the
/// writer's record keeps the format of earlier releases.
/// Its build process is recorded while it runs, and the record goes at its
/// reap (or at once, when the spawn fails); the writer record stays until
/// the build ends.
#[tokio::test]
async fn a_build_writer_has_its_adapter_and_its_process_recorded() {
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
    let record: serde_json::Map<String, serde_json::Value> =
        serde_json::from_slice(&std::fs::read(&records[0]).unwrap()).unwrap();
    let mut keys: Vec<_> = record.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["generation", "scopes", "start", "version", "vm"]);
    let owner = named(&vms.base, OWNER);
    assert_eq!(owner.len(), 1);
    let who: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&owner[0]).unwrap()).unwrap();
    assert_eq!(
        who,
        serde_json::to_value(Identity::of(std::process::id()).unwrap()).unwrap()
    );
    // Only the writer's record, its adapter's and the VM's folder (its
    // build record).
    let name = records[0].file_name().unwrap().to_str().unwrap().to_owned();
    let mine = [name.clone(), name.replace(WRITER, OWNER), vm_id("k")];
    let added: HashSet<_> = entries().difference(&before).cloned().collect();
    assert!(
        added.contains(&name) && added.iter().all(|e| mine.contains(e)),
        "{added:?}"
    );
    let mut cmd = Command::new("sleep");
    cmd.arg("0.2");
    let process = spawn_build_child(&mut cmd, &marker).unwrap();
    let pid = process.id().unwrap();
    let recorded: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&named(&vms.base, PROCESS)[0]).unwrap()).unwrap();
    assert_eq!(recorded["pid"], pid);
    let (_cancel, waiter) = wait_build_child(process, &marker);
    assert!(waiter.await.unwrap().unwrap().success());
    assert_eq!(named(&vms.base, PROCESS), Vec::<PathBuf>::new());
    assert_eq!(writer_records(&vms.base), records);
    // A spawn that fails leaves no record of its process.
    assert!(spawn_build_child(&mut Command::new("/nonexistent/build-process"), &marker).is_err());
    assert_eq!(named(&vms.base, PROCESS), Vec::<PathBuf>::new());
    drop(marker);
    assert_eq!(writer_records(&vms.base), Vec::<PathBuf>::new());
    assert_eq!(named(&vms.base, OWNER), Vec::<PathBuf>::new());
}

/// A record whose write fails part way (a full disk; here a limit on the
/// size of a file) leaves no file, also where there are no unnamed files. A
/// file that was at the name stays. The next sealed start works.
#[test]
fn a_record_whose_write_fails_is_removed() {
    if !forked("writers::a_record_whose_write_fails_is_removed") {
        return;
    }
    let (_t, root) = root();
    for dir in ["out", "free"] {
        fixture::directory(root.join(dir));
    }
    let vms = manager(&root);
    let there = root.join("there");
    std::fs::write(&there, b"another").unwrap();
    let who = serde_json::to_vec(&Identity::of(std::process::id()).unwrap()).unwrap();
    // SAFETY: an owned rlimit; both calls change this test process only.
    let limit = |size: Option<usize>| unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
        let mut now = std::mem::zeroed::<libc::rlimit>();
        assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &mut now), 0);
        now.rlim_cur = size.map_or(now.rlim_max, |size| size as libc::rlim_t);
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &now), 0);
    };
    // The adapter's record fits; the writer's, which is longer, does not.
    limit(Some(who.len()));
    let data = vec![b'x'; who.len() + 1];
    let record = root.join("record");
    let error = ledger::publish_named(&record, &data).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::EFBIG));
    assert!(!record.exists());
    let error = ledger::publish_named(&there, &data).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&there).unwrap(), b"another");
    assert!(build(&vms, "project", "k", &root.join("out")).is_err());
    limit(None);
    assert_eq!(writer_records(&vms.base), Vec::<PathBuf>::new());
    assert_eq!(named(&vms.base, OWNER).len(), 1);
    drop(reserve(&vms, &root, "k", &root.join("free")).unwrap());
    assert_eq!(named(&vms.base, OWNER), Vec::<PathBuf>::new());
}
