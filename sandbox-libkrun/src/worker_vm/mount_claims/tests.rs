// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
#[cfg(target_os = "linux")]
use crate::sealed::mounts::{MountAuthority, ProjectMountRoot};

thread_local! {
    /// Runs once before a proven record's folder is walked.
    pub(super) static BEFORE_WITNESS: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}
use crate::wire::scoped_auth_token;
#[cfg(target_os = "linux")]
use crate::wire::{SealMount, SealMountKind};

#[cfg(target_os = "linux")]
mod writers;

fn manager(root: &Path) -> WorkerVms {
    WorkerVms::new(
        root.join("control"),
        Some("project".into()),
        vec![root.into()],
    )
}

#[cfg(target_os = "linux")]
fn root() -> (tempfile::TempDir, PathBuf) {
    let t = fixture::area();
    fixture::directory(t.path().join("control"));
    let root = t.path().canonicalize().unwrap();
    (t, root)
}

#[cfg(target_os = "linux")]
fn admit(root: &Path, paths: &[PathBuf]) -> PinnedMountSet {
    let project = ProjectMountRoot::open(root).unwrap();
    let mounts: Vec<_> = paths
        .iter()
        .enumerate()
        .map(|(i, p)| SealMount {
            host_path: p.to_str().unwrap().into(),
            guest_path: format!("/data{i}"),
            kind: if p.is_file() {
                SealMountKind::File
            } else {
                SealMountKind::Directory
            },
            read_only: false,
        })
        .collect();
    PinnedMountSet::admit(&project, &mounts, MountAuthority::Project, &[]).unwrap()
}

fn build(vms: &WorkerVms, auth: &str, key: &str, path: &Path) -> Result<Arc<Marker>, SandboxError> {
    vms.claim_build_output(auth, key, path, path.to_str().unwrap(), &[])
        .map(|(_, m)| m)
}

#[cfg(target_os = "linux")]
fn reserve<'a>(
    vms: &'a WorkerVms,
    root: &Path,
    key: &str,
    path: &Path,
) -> Result<SealedWriteReservation<'a>, SandboxError> {
    let labels = [path.to_owned()];
    vms.reserve_sealed_writes("project", key, &admit(root, &labels), &labels)
}

#[test]
fn ordinary_project_and_scoped_build_rules_do_not_depend_on_overlap_support() {
    let tmp = super::super::state_dir::private_tempdir();
    let root = tmp.path().canonicalize().unwrap();
    let vms = manager(&root);
    let a = root.join("one");
    let b = root.join("two");
    let ka = scoped_auth_token("project", "a");
    let kb = scoped_auth_token("project", "b");
    let first = build(&vms, &ka, "a", &a).unwrap();
    let second = build(&vms, &kb, "b", &b).unwrap();
    assert!(build(&vms, &kb, "b", &a).is_err());
    // A project token still overrides either scoped build-dir record, without moving it.
    let project = build(&vms, "project", "other", &a).unwrap();
    assert_eq!(read_build_dir(&vms.base, &vm_id("a"), "project"), Some(a));
    drop((first, second, project));
}

#[cfg(target_os = "linux")]
#[test]
fn independent_process_can_claim_a_disjoint_seal_and_build_but_not_overlap() {
    // An inert second invocation of this exact test owns a fresh manager, not the first
    // process's locks, slots, token source, FDs, or Drop guards. Fixtures only.
    const FIXTURE: &str = "III_TEST_MOUNT_LEDGER_PRIVATE_FIXTURE";
    if let Some(p) = std::env::var_os(FIXTURE) {
        // This exact-test subprocess creates the build output itself, like a private manager.
        nix::sys::stat::umask(nix::sys::stat::Mode::from_bits_truncate(0o077));
        let root = PathBuf::from(p);
        let vms = manager(&root);
        let two = reserve(&vms, &root, "second", &root.join("b")).unwrap();
        let three = build(&vms, "project", "third", &root.join("c")).unwrap();
        assert!(build(&vms, "project", "overlap", &root.join("a/absent")).is_err());
        assert!(!root.join("a/absent").exists());
        assert!(reserve(&vms, &root, "ancestor", &root.join("b/sub")).is_err());
        assert!(reserve(&vms, &root, "same-key", &root.join("a")).is_err());
        drop((three, two));
        return;
    }
    let (_t, root) = root();
    for dir in ["a", "b/sub", "d"] {
        fixture::directory(root.join(dir));
    }
    let vms = manager(&root);
    let held = reserve(&vms, &root, "first", &root.join("a")).unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "worker_vm::mount_claims::tests::independent_process_can_claim_a_disjoint_seal_and_build_but_not_overlap"])
        .env(FIXTURE, &root).status().unwrap();
    assert!(status.success());
    assert!(root.join("c").is_dir()); // child actually ran
    assert!(reserve(&manager(&root), &root, "first", &root.join("d")).is_err());
    drop(held);
    drop(reserve(&vms, &root, "first", &root.join("d")).unwrap());
}

#[cfg(target_os = "linux")]
#[test]
fn persisted_record_and_detached_writer_are_separate_positive_claims() {
    let (_t, root) = root();
    let a = manager(&root);
    let b = manager(&root);
    let output = root.join("build/out");
    let moved = root.join("moved");
    let free = root.join("free");
    for p in [&free, &output, &moved] {
        fixture::directory(p);
    }
    let auth = scoped_auth_token("project", "builder");
    let writer = build(&a, &auth, "builder", &output).unwrap();
    let detached = Arc::clone(&writer);
    drop(writer); // the request future vanished; the blocking writer owns its clone
    drop(build(&a, &auth, "builder", &moved).unwrap()); // same key moved its persisted record
    let disjoint = reserve(&b, &root, "seal", &free).unwrap();
    fixture::directory(output.join("child"));
    for p in [&output, &root.join("build"), &output.join("child"), &moved] {
        assert!(reserve(&b, &root, "other", p).is_err());
    }
    drop(detached);
    let grant = reserve(&b, &root, "other", &output).unwrap();
    for p in [&output, &root.join("build"), &output.join("child")] {
        assert!(build(&a, "project", "overlap", p).is_err());
    }
    drop((grant, disjoint));
    assert!(reserve(&b, &root, "other", &moved).is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn failed_or_cancelled_start_releases_only_its_pending_batch() {
    let (_t, root) = root();
    let vms = manager(&root);
    let labels = [root.join("a"), root.join("b")];
    for p in &labels {
        fixture::directory(p);
    }
    let pins = admit(&root, &labels);
    let request = || vms.reserve_sealed_writes("project", "key", &pins, &labels);
    assert!(
        vms.reserve_sealed_writes(&scoped_auth_token("project", "key"), "key", &pins, &labels)
            .is_err()
    );
    assert!(
        vms.reserve_sealed_writes(
            "project",
            "key",
            &pins,
            &[labels[1].clone(), labels[0].clone()]
        )
        .is_err()
    );
    assert!(
        vms.reserve_sealed_writes("project", "key", &pins, &labels[..1])
            .is_err()
    );
    let reservation = request().unwrap();
    if let Some(Slot::Preparing(_, _, cancelled)) = vms.slots().get_mut(&vm_id("key")) {
        *cancelled = true;
    }
    assert!(reservation.launch(Command::new("unused"), vec![]).is_err());
    drop(request().unwrap()); // cancelled before launch
    std::fs::rename(&labels[0], root.join("moved")).unwrap();
    fixture::directory(&labels[0]);
    assert!(request().is_err());
    drop(reserve(&vms, &root, "key", &labels[1]).unwrap());
}

#[cfg(target_os = "linux")]
#[test]
fn ambiguous_or_replaced_reap_never_releases_or_rebinds_the_key() {
    for outcome in ["reaped", "lost-wait", "cancelled-wait", "replaced"] {
        let (_t, root) = root();
        let vms = manager(&root);
        let next = manager(&root);
        let a = root.join("a");
        let b = root.join("b");
        for p in [&a, &b] {
            fixture::directory(p);
        }
        let SealedWriteReservation { pending, marker } = reserve(&vms, &root, "k", &a).unwrap();
        let waiter = marker.spawned();
        drop(pending);
        if outcome == "replaced" {
            // Isolated cleanup fault: a recovery tool replaced the file. Even identical
            // bytes aren't the generation's original inode, and must be left untouched.
            let path = vms.base.join(".sealed-write-claims-v1").join(vm_id("k"));
            let tmp = root.join("copy");
            std::fs::copy(&path, &tmp).unwrap();
            std::fs::rename(tmp, path).unwrap();
        }
        match outcome {
            "cancelled-wait" => drop(waiter),
            "lost-wait" => assert!(!waiter.finish(None)),
            _ => assert_eq!(
                waiter.finish(Some(std::process::ExitStatus::from_raw(0))),
                outcome == "reaped"
            ),
        }
        assert_eq!(reserve(&next, &root, "k", &b).is_ok(), outcome == "reaped");
        assert_eq!(
            build(&next, "project", "writer", &a).is_ok(),
            outcome == "reaped"
        );
        assert_eq!(
            launch_key(&next.base, &vm_id("k"), None).is_ok(),
            outcome == "reaped"
        );
        drop(reserve(&next, &root, "independent", &b).unwrap());
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn cancelled_build_keeps_the_actual_child_claim_until_wait() {
    let (_t, root) = root();
    let vms = manager(&root);
    let output = root.join("output");
    fixture::directory(&output);
    let marker = build(&vms, "project", "builder", &output).unwrap();
    let mut child = Command::new("/bin/cat")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let _keep_inert = child.stdin.take().unwrap();
    let (cancel, waiter) = wait_build_child(child, &marker);
    drop(marker);
    assert!(reserve(&vms, &root, "other", &output).is_err());
    drop(cancel);
    assert!(!waiter.await.unwrap().unwrap().success());
    drop(reserve(&vms, &root, "other", &output).unwrap());
}

/// Review C14: on the writes route the record of an earlier session (another
/// token) reserves its folder as a record of this session does. A recorded
/// folder that is gone refuses only a run with a writable folder at or above
/// its path, with a message that names no host path; never S216.
#[cfg(target_os = "linux")]
#[test]
fn an_earlier_sessions_build_folder_stays_reserved() {
    use std::os::unix::fs::PermissionsExt;
    let (_t, root) = root();
    let vms = manager(&root);
    let record = |key: &str, dir: &Path| {
        let vm = vms.base.join(vm_id(key));
        crate::worker_vm::state_dir::private_dirs(&vm).unwrap();
        crate::worker_vm::store_build_dir(
            &File::open(&vm).unwrap(),
            key,
            dir,
            "an-earlier-session",
        )
        .unwrap();
    };
    let file = |path: &Path| {
        std::fs::write(path, b"fixture").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    };
    let out = root.join("out");
    fixture::directory(&out);
    file(&out.join("f"));
    let elsewhere = root.join("elsewhere");
    file(&elsewhere);
    record("old", &out);
    let refused = reserve(&vms, &root, "in", &out.join("f")).err().unwrap();
    assert!(refused.to_string().contains("overlapping"), "{refused}");
    drop(reserve(&vms, &root, "out", &elsewhere).unwrap());

    let tree = root.join("tree");
    let side = root.join("side");
    fixture::directory(&tree);
    fixture::directory(&side);
    record("gone", &tree.join("build/out"));
    let labels = [elsewhere.clone()];
    let pins = admit(&root, &labels);
    let folder = |dir: &Path| writable_root(&File::open(dir).unwrap()).unwrap();
    let start = |roots: &[FolderRoot]| {
        vms.reserve_sealed_generation(
            "project",
            "w",
            ReservationPins::Direct(&pins),
            &labels,
            roots,
            None,
        )
    };
    // A writable folder of the run above the gone folder.
    let above = start(&[folder(&tree)]).err().unwrap();
    assert_eq!(above.code().as_str(), "S505", "{above}");
    let text = above.to_string();
    assert!(
        text.contains("`<host root>/tree/build/out`") && text.contains("does not exist"),
        "{text}"
    );
    assert!(!text.contains(root.to_str().unwrap()), "{text}");
    // A writable folder elsewhere.
    drop(start(&[folder(&side)]).unwrap());
    // A read-only folder is no writable root of the run
    // (`writable_roots`), so one above the gone folder is none here.
    drop(start(&[]).unwrap());
}

/// Review C14, after review: an unproven record's folder is not audited (it
/// may be another project's): one outside the host roots, or with a link
/// in it, refuses no writes start whose grants are elsewhere. A gone folder
/// refuses a run with only writable folders too, when one is at or above
/// it, also when a part above it is now a file; never the run's own.
#[cfg(target_os = "linux")]
#[test]
fn an_earlier_sessions_build_folder_refuses_only_near_its_grants() {
    use std::os::unix::fs::PermissionsExt;
    let (_t, root) = root();
    let vms = manager(&root);
    let record = |key: &str, dir: &Path| {
        let vm = vms.base.join(vm_id(key));
        crate::worker_vm::state_dir::private_dirs(&vm).unwrap();
        crate::worker_vm::store_build_dir(
            &File::open(&vm).unwrap(),
            key,
            dir,
            "an-earlier-session",
        )
        .unwrap();
    };
    let elsewhere = root.join("elsewhere");
    std::fs::write(&elsewhere, b"fixture").unwrap();
    std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o600)).unwrap();
    // Another project's build folder, outside the host roots.
    let other = fixture::area();
    let foreign = other.path().join("out");
    fixture::directory(&foreign);
    record("foreign", &foreign);
    // An old build folder with a link in it.
    let linked = root.join("linked");
    fixture::directory(&linked);
    std::os::unix::fs::symlink("/etc", linked.join("link")).unwrap();
    record("linked", &linked);
    drop(reserve(&vms, &root, "files", &elsewhere).unwrap());

    let tree = root.join("tree");
    let side = root.join("side");
    fixture::directory(&tree);
    fixture::directory(&side);
    std::fs::write(tree.join("file"), b"fixture").unwrap();
    record("gone", &tree.join("build/out"));
    record("under-a-file", &tree.join("file/out"));
    // The run's own build folder, gone, in its own writable folder.
    record("own", &side.join("own/out"));
    drop(reserve(&vms, &root, "files", &elsewhere).unwrap());
    let none = admit(&root, &[]);
    let folder = |dir: &Path| writable_root(&File::open(dir).unwrap()).unwrap();
    let folders = |key: &str, roots: &[FolderRoot]| {
        vms.reserve_sealed_generation(
            "project",
            key,
            ReservationPins::Direct(&none),
            &[],
            roots,
            None,
        )
    };
    let above = folders("folders", &[folder(&tree)]).err().unwrap();
    assert_eq!(above.code().as_str(), "S505", "{above}");
    drop(folders("own", &[folder(&side)]).unwrap());
    std::fs::remove_dir_all(vms.base.join(vm_id("gone"))).unwrap();
    // Only the record under the file is left above `tree`.
    let file = folders("folders", &[folder(&tree)]).err().unwrap();
    assert!(
        file.to_string().contains("`<host root>/tree/file/out`"),
        "{file}"
    );
    std::fs::remove_dir_all(vms.base.join(vm_id("under-a-file"))).unwrap();
    drop(folders("folders", &[folder(&tree)]).unwrap());
}

/// A `build-dir` record of VM `key`, proven when `token` is the manager's.
#[cfg(target_os = "linux")]
fn record_with(vms: &WorkerVms, key: &str, dir: &Path, token: &str) {
    let vm = vms.base.join(vm_id(key));
    crate::worker_vm::state_dir::private_dirs(&vm).unwrap();
    crate::worker_vm::store_build_dir(&File::open(&vm).unwrap(), key, dir, token).unwrap();
}

/// `path`, absolute, named from the test process's working directory: a
/// relative name that resolves.
#[cfg(target_os = "linux")]
fn from_cwd(path: &Path) -> PathBuf {
    let cwd = std::env::current_dir().unwrap();
    let mut name: PathBuf = std::iter::repeat_n("..", cwd.components().count() - 1).collect();
    name.push(path.strip_prefix("/").unwrap());
    assert_eq!(name.canonicalize().ok(), path.canonicalize().ok());
    name
}

#[cfg(target_os = "linux")]
fn private_file(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, b"fixture").unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

/// Review C14 round 2: an unproven record is a hint. A link at its name or
/// above it, a FIFO, a folder others can write, one on another file system,
/// a name that is not absolute: none refuses a writes start whose file is
/// elsewhere. Its folder that holds the file refuses by identity, also
/// through a link above the name, and names the VM.
#[cfg(target_os = "linux")]
#[test]
fn an_unproven_record_refuses_only_a_containment_by_identity() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let (_t, root) = root();
    let vms = manager(&root);
    let record = |key: &str, dir: &Path| record_with(&vms, key, dir, "an-earlier-session");
    let data = root.join("data");
    fixture::directory(&data);
    private_file(&data.join("f"));
    let apart = root.join("apart");
    fixture::directory(apart.join("out"));
    symlink(&data, root.join("named")).unwrap();
    record("a link at the name", &root.join("named"));
    symlink(&apart, root.join("above")).unwrap();
    record("a link above the name", &root.join("above/out"));
    nix::unistd::mkfifo(&root.join("fifo"), nix::sys::stat::Mode::S_IRWXU).unwrap();
    record("a FIFO", &root.join("fifo"));
    let shared = root.join("shared");
    fixture::directory(&shared);
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o777)).unwrap();
    record("others can write", &shared);
    let elsewhere = tempfile::tempdir_in("/tmp").unwrap();
    record("another file system", elsewhere.path());
    // A relative name of the folder that holds the file.
    record("relative", &from_cwd(&data));
    drop(reserve(&vms, &root, "file", &data.join("f")).unwrap());

    let links = fixture::area();
    symlink(&root, links.path().join("root")).unwrap();
    record("holder", &links.path().join("root/data"));
    let held = reserve(&vms, &root, "file", &data.join("f")).err().unwrap();
    assert_eq!(held.code().as_str(), "S505", "{held}");
    let text = held.to_string();
    assert!(
        text.contains("overlapping") && text.contains(&format!("VM {}", vm_id("holder"))),
        "{text}"
    );
}

/// Review C14 round 2: a gone record whose path passes one of the run's
/// writable exact files, now a part of that path, is refused: a build that
/// makes the folder again replaces the file. Also the run's own record.
/// Round 3: also a record that names the file itself, proven or not; never
/// an unproven one that names a link to it.
#[cfg(target_os = "linux")]
#[test]
fn a_gone_record_over_a_writable_file_is_refused() {
    let (_t, root) = root();
    let vms = manager(&root);
    let build = root.join("build");
    private_file(&build);
    std::os::unix::fs::symlink(&build, root.join("link")).unwrap();
    record_with(
        &vms,
        "unproven link",
        &root.join("link"),
        "an-earlier-session",
    );
    drop(reserve(&vms, &root, "file", &build).unwrap());
    let cases = [
        ("old", "an-earlier-session", "build/out"),
        ("file", "project", "build/out"),
        ("unproven", "an-earlier-session", "build"),
        ("proven", "project", "build"),
    ];
    for (key, token, name) in cases {
        record_with(&vms, key, &root.join(name), token);
        let over = reserve(&vms, &root, "file", &build).err().unwrap();
        assert_eq!(over.code().as_str(), "S505", "{over}");
        let text = over.to_string();
        assert!(
            text.contains(&format!("`<host root>/{name}`"))
                && text.contains("over a writable file")
                && text.contains(&vm_id(key)),
            "{text}"
        );
        std::fs::remove_dir_all(vms.base.join(vm_id(key))).unwrap();
    }
    drop(reserve(&vms, &root, "file", &build).unwrap());
}

/// Round 3: a refusal for a proven record names its VM too.
#[cfg(target_os = "linux")]
#[test]
fn a_proven_records_refusal_names_its_vm() {
    let (_t, root) = root();
    let vms = manager(&root);
    let out = root.join("out");
    fixture::directory(&out);
    private_file(&out.join("f"));
    record_with(&vms, "proven", &out, "project");
    let held = reserve(&vms, &root, "file", &out.join("f")).err().unwrap();
    assert_eq!(held.code().as_str(), "S505", "{held}");
    let text = held.to_string();
    assert!(
        text.contains("overlapping") && text.contains(&format!("VM {}", vm_id("proven"))),
        "{text}"
    );
}

/// Review C14 round 2: a proven folder removed while the start walks it is
/// gone, not refused.
#[cfg(target_os = "linux")]
#[test]
fn a_proven_folder_removed_while_walked_is_gone() {
    let (_t, root) = root();
    let vms = manager(&root);
    let out = root.join("out");
    fixture::directory(&out);
    record_with(&vms, "proven", &out, "project");
    private_file(&root.join("f"));
    BEFORE_WITNESS.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || std::fs::remove_dir(&out).unwrap()));
    });
    drop(reserve(&vms, &root, "file", &root.join("f")).unwrap());
    assert!(BEFORE_WITNESS.with(|h| h.borrow().is_none()));
}

/// Review C14 round 2: a start with writable folders only reads the records
/// it can and skips the others: no S216, and a name that is not absolute
/// names no folder, also one that resolves to a gone folder in the run's
/// writable folder. Round 3: S216 names the VM of the record.
#[cfg(target_os = "linux")]
#[test]
fn a_folder_only_start_skips_records_it_cannot_use() {
    let (_t, root) = root();
    let vms = manager(&root);
    let tree = root.join("tree");
    fixture::directory(&tree);
    let vm = vms.base.join(vm_id("legacy"));
    crate::worker_vm::state_dir::private_dirs(&vm).unwrap();
    std::fs::write(vm.join(BUILD_DIR_RECORD), b"incomplete").unwrap();
    let relative = from_cwd(&tree).join("build/out");
    record_with(&vms, "relative", &relative, "an-earlier-session");
    let none = admit(&root, &[]);
    let roots = [writable_root(&File::open(&tree).unwrap()).unwrap()];
    drop(
        vms.reserve_sealed_generation(
            "project",
            "folders",
            ReservationPins::Direct(&none),
            &[],
            &roots,
            None,
        )
        .unwrap(),
    );
    private_file(&root.join("f"));
    let unread = reserve(&vms, &root, "file", &root.join("f")).err().unwrap();
    assert_eq!(unread.code().as_str(), "S216", "{unread}");
    let named = format!(
        "VM {} (`~/.iii/sandbox/workers/{}/{BUILD_DIR_RECORD}`)",
        vm_id("legacy"),
        vm_id("legacy")
    );
    assert!(unread.to_string().contains(&named), "{unread}");
}

#[cfg(target_os = "linux")]
#[test]
fn unknown_topologies_and_records_remain_exclusions() {
    let (_t, root) = root();
    let vms = manager(&root);
    let a = root.join("a");
    let b = root.join("b");
    fixture::directory(&a);
    fixture::directory(&b);
    use std::os::unix::fs::PermissionsExt;
    // Rev 3.6e: group write is allowed; write by others is not.
    std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o770)).unwrap();
    drop(reserve(&vms, &root, "group", &a).unwrap());
    std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert!(reserve(&vms, &root, "shared", &a).is_err());
    fixture::directory(a.join("private"));
    assert!(reserve(&vms, &root, "shared-ancestor", &a.join("private")).is_err());
    std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(a.join("one"), b"fixture").unwrap();
    std::fs::set_permissions(a.join("one"), std::fs::Permissions::from_mode(0o600)).unwrap();
    // Admission rejects an already-linked leaf (covered by the mounts suite).
    // Exercise the independent reservation check when the link count changes
    // after admission, keeping the same open pin and label throughout.
    let labels = [a.join("one")];
    let pins = admit(&root, &labels);
    std::fs::hard_link(&labels[0], b.join("two")).unwrap();
    assert!(reserve(&vms, &root, "a", &a).is_err());
    assert!(matches!(
        vms.reserve_sealed_writes("project", "file", &pins, &labels),
        Err(SandboxError::BuildDirRefused(_))
    ));
    std::fs::remove_file(b.join("two")).unwrap();
    drop(
        vms.reserve_sealed_writes("project", "file", &pins, &labels)
            .unwrap(),
    );
    let old = vms.base.join(".active-build-writer-unknown");
    std::fs::write(&old, b"").unwrap();
    // Review L3: the refusal names the planted entry.
    let refused = reserve(&vms, &root, "k", &a).err().unwrap().to_string();
    assert!(
        refused.contains("`.active-build-writer-unknown`"),
        "{refused}"
    );
    assert!(old.exists());
    drop(build(&vms, "project", "other", &b).unwrap());
    std::fs::remove_file(old).unwrap();
    let bad = vms.base.join(vm_id("legacy")).join(BUILD_DIR_RECORD);
    std::fs::create_dir_all(bad.parent().unwrap()).unwrap();
    std::fs::write(&bad, b"incomplete").unwrap();
    assert!(reserve(&vms, &root, "k", &a).is_err());
    assert!(bad.exists());
    let old = vms.base.join(".sealed-write-reservation");
    std::fs::write(&old, b"").unwrap();
    assert!(build(&vms, "project", "writer", &b).is_err());
    assert!(old.exists());
}

/// Runs `name` alone in a fresh test process, so the raised soft
/// `RLIMIT_NOFILE` stays out of the other tests. True in that process.
#[cfg(target_os = "linux")]
fn forked(name: &str) -> bool {
    if std::env::var("MOUNT_CLAIMS_CASE").as_deref() == Ok(name) {
        return true;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .env("MOUNT_CLAIMS_CASE", name)
        .args([
            "--exact",
            &format!("{}::{name}", module_path!().split_once("::").unwrap().1),
            "--nocapture",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    false
}

/// A hang guard only, not a speed bound: a loaded runner is slow. The
/// complexity is proved by a ratio (`linear`).
#[cfg(target_os = "linux")]
pub(super) const HANG: std::time::Duration = std::time::Duration::from_secs(20);

/// Proves `time(n)` is linear, not quadratic, under any load: the best of 3
/// for 500 and for 5000, in this process and the same way. The ratio is
/// about 10 if linear and about 100 if quadratic. Returns the best for 5000.
#[cfg(target_os = "linux")]
pub(super) fn linear(mut time: impl FnMut(usize) -> std::time::Duration) -> std::time::Duration {
    let mut best = |n| (0..3).map(|_| time(n)).min().unwrap();
    let (small, big) = (best(500), best(5000));
    eprintln!("500 in {small:?}, 5000 in {big:?}");
    assert!(big < HANG, "5000 in {big:?}");
    let ratio = big.as_secs_f64() / small.as_secs_f64().max(1e-9);
    assert!(
        ratio < 30.0,
        "500 in {small:?}, 5000 in {big:?}: ratio {ratio:.1}"
    );
    big
}

/// R7 rev 3, no caps: `n` writable host files in one run, in a fresh adapter
/// state; the record holds every scope and reads back; a second run is
/// compared against it; the same file in another run is refused. Returns
/// the time of the first reservation alone, or `None` if the host cannot
/// open `n` files.
#[cfg(target_os = "linux")]
fn reserve_many(n: usize) -> Option<std::time::Duration> {
    use crate::sealed::mounts::mediated::{EligibleFiles, HostFile};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    if let Err(e) = crate::sealed::exact_file::reserve_descriptors(n + 2) {
        eprintln!("skipped: {e}");
        return None;
    }
    let (_t, root) = root();
    let vms = manager(&root);
    let dir = root.join("files");
    fixture::directory(&dir);
    let file = |name: String| {
        let path = dir.join(name);
        let pin = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap();
        let m = pin.metadata().unwrap();
        let mount = SealMount {
            host_path: path.to_str().unwrap().into(),
            guest_path: format!("/data/{}", path.file_name().unwrap().to_str().unwrap()),
            kind: SealMountKind::File,
            read_only: false,
        };
        let host = HostFile {
            pin,
            identity: (m.dev(), m.ino()),
            chain: vec![],
        };
        (mount, host, path)
    };
    let set = |files: Vec<(SealMount, HostFile, PathBuf)>| {
        let (mut mounts, mut hosts, mut labels) = (vec![], vec![], vec![]);
        for (m, h, l) in files {
            mounts.push(m);
            hosts.push(h);
            labels.push(l);
        }
        let set = EligibleFiles::host(&mounts, MountAuthority::Project, hosts).unwrap();
        (set, labels)
    };
    let (many, labels) = set((0..n).map(|i| file(format!("f{i}"))).collect());
    let start = std::time::Instant::now();
    let reservation = vms
        .reserve_sealed_generation(
            "project",
            "many",
            ReservationPins::Host(&many),
            &labels,
            &[],
            None,
        )
        .unwrap();
    let reserved = start.elapsed();
    assert!(reserved < HANG, "{n} files reserved in {reserved:?}");
    let records = ledger::seals(&vms.base).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(
        records.into_iter().next().unwrap().scopes().unwrap().len(),
        n
    );
    let (one, label) = set(vec![file("other".into())]);
    let start = std::time::Instant::now();
    drop(
        vms.reserve_sealed_generation(
            "project",
            "one",
            ReservationPins::Host(&one),
            &label,
            &[],
            None,
        )
        .unwrap(),
    );
    let took = start.elapsed();
    assert!(took < HANG, "one file against {n} reserved in {took:?}");
    let first = std::fs::File::options()
        .read(true)
        .write(true)
        .open(&labels[0])
        .unwrap();
    let m = first.metadata().unwrap();
    let again = EligibleFiles::host(
        &[SealMount {
            host_path: labels[0].to_str().unwrap().into(),
            guest_path: "/data/again".into(),
            kind: SealMountKind::File,
            read_only: false,
        }],
        MountAuthority::Project,
        vec![HostFile {
            pin: first,
            identity: (m.dev(), m.ino()),
            chain: vec![],
        }],
    )
    .unwrap();
    let refused = vms
        .reserve_sealed_generation(
            "project",
            "again",
            ReservationPins::Host(&again),
            &labels[..1],
            &[],
            None,
        )
        .err()
        .unwrap();
    assert!(refused.to_string().contains("overlapping"), "{refused}");
    drop(reservation);
    Some(reserved)
}

/// 5000 files reserve in linear time: compared with 500, not timed alone.
#[cfg(target_os = "linux")]
#[test]
fn five_thousand_host_files_reserve_in_one_run() {
    if forked("five_thousand_host_files_reserve_in_one_run")
        && crate::sealed::exact_file::reserve_descriptors(5002).is_ok()
    {
        linear(|n| reserve_many(n).unwrap());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn ten_thousand_host_files_reserve_in_one_run() {
    if forked("ten_thousand_host_files_reserve_in_one_run") {
        reserve_many(10_000);
    }
}

/// A new file only its owner may write, whatever the umask.
#[cfg(target_os = "linux")]
fn private(path: &Path) {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap();
}

/// R7 rev 3, no caps: an exact file 70 folders deep reserves on both
/// routes; a build's writable folder with 20,000 entries and a 70-deep path
/// is audited next to a sealed write, both ways.
#[cfg(target_os = "linux")]
#[test]
fn deep_and_big_grants_reserve_without_caps() {
    use crate::sealed::mounts::mediated::{EligibleFiles, HostFile};
    use std::os::unix::fs::MetadataExt;
    let (_t, root) = root();
    let vms = manager(&root);
    let parts: Vec<String> = (0..70).map(|i| format!("d{i}")).collect();
    let deep = root.join("deep").join(parts.join("/"));
    fixture::directory(&deep);
    let file = deep.join("f");
    private(&file);
    // The direct route.
    drop(reserve(&vms, &root, "direct", &file).unwrap());
    // The host route.
    let pin = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&file)
        .unwrap();
    let m = pin.metadata().unwrap();
    let mount = SealMount {
        host_path: file.to_str().unwrap().into(),
        guest_path: "/data/f".into(),
        kind: SealMountKind::File,
        read_only: false,
    };
    let host = EligibleFiles::host(
        &[mount],
        MountAuthority::Project,
        vec![HostFile {
            pin,
            identity: (m.dev(), m.ino()),
            chain: vec![],
        }],
    )
    .unwrap();
    let labels = [file.clone()];
    let seal = vms
        .reserve_sealed_generation(
            "project",
            "host",
            ReservationPins::Host(&host),
            &labels,
            &[],
            None,
        )
        .unwrap();
    // A build next to the sealed write: its writable folder is audited.
    let big = root.join("big");
    fixture::directory(big.join(parts.join("/")));
    for i in 0..20_000 {
        private(&big.join(format!("f{i}")));
    }
    let mounts = [WorkerMount {
        host_path: big.to_str().unwrap().into(),
        guest_path: "/big".into(),
        read_only: false,
    }];
    let out = root.join("out");
    let start = std::time::Instant::now();
    let (_, writer) = vms
        .claim_build_output("project", "build", &out, out.to_str().unwrap(), &mounts)
        .unwrap();
    let took = start.elapsed();
    eprintln!("build next to a seal: {took:?}");
    drop(seal);
    // A sealed write next to that build audits its writable folder too.
    let other = root.join("other");
    private(&other);
    drop(reserve(&vms, &root, "after", &other).unwrap());
    drop(writer);
    assert!(took < HANG, "{took:?}");
}

/// Review L4/L7: a marker holds its own open of the state folder, never a
/// copy of the lock's, and a release locks an open of its own: with a
/// `try_clone` in `Marker::create` or in `release`, the flock would stay
/// held for as long as the marker lives.
#[cfg(target_os = "linux")]
#[test]
fn a_marker_never_keeps_the_state_folder_lock() {
    let (_t, root) = root();
    let vms = manager(&root);
    let free_now = || {
        let proven = crate::worker_vm::state_dir::ensure(&vms.state_root, &vms.base).unwrap();
        crate::worker_vm::state_dir::reopen(&proven)
            .unwrap()
            .try_lock()
            .is_ok()
    };
    // A child that another test forks shares each open file until it runs
    // its program: the lock can stay a moment after the last close here.
    let free = || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !free_now() {
            if std::time::Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        true
    };
    let lock = vms.lock_build_dirs().unwrap().unwrap();
    let marker = Marker::create(
        &vms.base,
        Some(&lock),
        Record::new(vm_id("k"), Some(0), Some(vec![])),
        vec![],
        false,
    )
    .unwrap();
    assert!(!free_now());
    drop(lock);
    // `retain` before a failed check: a marker that keeps the lock would
    // wait for it in its own `Drop`, and the test would hang.
    marker.retain();
    assert!(free(), "the marker keeps the lock it was made under");
    marker.release().unwrap();
    assert!(free(), "the release left its lock held");
}

/// Review M1: two adapter processes (two `WorkerVms` on one state folder).
/// The sealed reservation of one reads `<vm_id>/state.json` before the flock;
/// an ordinary start of the other boots the key before the reservation gets
/// the flock. Under the flock the reservation sees that boot.
#[cfg(target_os = "linux")]
#[test]
fn a_sealed_reservation_follows_a_boot_of_another_adapter() {
    let (_t, root) = root();
    let (a, b) = (manager(&root), manager(&root));
    let id = vm_id("k");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (sealed, ordinary) = std::thread::scope(|s| {
        // The reservation waits here, after its read and before the flock.
        let held = a.claims.lock().unwrap();
        let sealed = s.spawn(|| {
            a.reserve_sealed_writes("project", "k", &admit(&root, &[]), &[])
                .map(|r| r.instance().get())
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !matches!(a.slots().get(&id), Some(Slot::Preparing(1, ..))) {
            assert!(std::time::Instant::now() < deadline, "no reservation waits");
            std::thread::yield_now();
        }
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "exit 0"]);
        let ordinary = rt
            .block_on(async { b.launch("k", cmd, Vec::new(), None, false) })
            .unwrap()
            .instance;
        drop(held);
        (sealed.join().unwrap().unwrap(), ordinary)
    });
    assert_eq!((ordinary, sealed), (1, 2));
}

/// Review M1: a sealed launch never boots an instance that `<vm_id>/state.json`
/// already records.
#[cfg(target_os = "linux")]
#[test]
fn a_sealed_launch_refuses_an_instance_already_booted() {
    let (_t, root) = root();
    let vms = manager(&root);
    let reservation = vms
        .reserve_sealed_writes("project", "k", &admit(&root, &[]), &[])
        .unwrap();
    let base = crate::worker_vm::state_dir::ensure(&vms.state_root, &vms.base).unwrap();
    let dir = crate::worker_vm::state_dir::vm_dir_proven(&base, &vms.base, &vm_id("k")).unwrap();
    crate::worker_vm::store_instance(&dir, reservation.instance().get()).unwrap();
    let err = reservation
        .launch(Command::new("unused"), vec![])
        .unwrap_err();
    assert!(matches!(err, SandboxError::StateBusy { .. }), "{err:?}");
}

/// The adapter-state limits stay, with a typed error that names them.
#[cfg(target_os = "linux")]
#[test]
fn adapter_state_limits_are_typed() {
    let (_t, root) = root();
    let vms = manager(&root);
    let file = root.join("f");
    private(&file);
    let mut markers = Vec::new();
    for i in 0..128 {
        let marker = Marker::create(
            &vms.base,
            None,
            Record::new(vm_id(&format!("k{i}")), Some(0), Some(vec![])),
            vec![],
            false,
        )
        .unwrap();
        marker.retain();
        markers.push(marker);
    }
    let error = reserve(&vms, &root, "full", &file).err().unwrap();
    assert!(
        matches!(&error, SandboxError::ResourceLimit(m)
            if m.contains("at most 128 (RECORD_LIMIT, an adapter state limit)")),
        "{error}"
    );
    drop(markers);
    std::fs::remove_dir_all(vms.base.join(".sealed-write-claims-v1")).unwrap();
    for i in 0..=STATE_ENTRY_LIMIT {
        std::fs::write(vms.base.join(format!("e{i}")), b"").unwrap();
    }
    let error = reserve(&vms, &root, "entries", &file).err().unwrap();
    assert!(
        matches!(&error, SandboxError::ResourceLimit(m)
            if m.contains("at most 4096 (STATE_ENTRY_LIMIT, an adapter state limit)")),
        "{error}"
    );
}

/// The folders the adapter makes for a build output are 0755 under umask
/// 002 and 000, and 0700 under 077: never writable by others, so a build
/// next to a sealed write is not refused. In its own process: the umask is
/// process-wide.
#[cfg(target_os = "linux")]
#[test]
fn build_output_folders_are_trusted_under_any_umask() {
    use std::os::unix::fs::MetadataExt;
    if !forked("build_output_folders_are_trusted_under_any_umask") {
        return;
    }
    let (_t, root) = root();
    let vms = manager(&root);
    let file = root.join("f");
    private(&file);
    let seal = reserve(&vms, &root, "seal", &file).unwrap();
    for (umask, expected) in [(0o002, 0o755), (0o000, 0o755), (0o077, 0o700)] {
        nix::sys::stat::umask(nix::sys::stat::Mode::from_bits_truncate(umask));
        let new = root.join(format!("new-{umask:03o}"));
        let out = new.join("out");
        let (_, writer) = vms
            .claim_build_output("project", "build", &out, out.to_str().unwrap(), &[])
            .unwrap();
        for dir in [new, out] {
            let mode = std::fs::metadata(&dir).unwrap().mode() & 0o7777;
            assert_eq!(mode, expected, "umask {umask:03o}: {}", dir.display());
        }
        drop(writer);
    }
    drop(seal);
}

/// Rev 3.6d, under umask 002 with a fresh home: a writable sealed
/// reservation passes, and the adapter's folders, `~/.iii` too since the
/// adapter made it, end 0700. A pre-existing 0775 `~/.iii/sandbox` and state
/// folder are set to 0700; a 0775 `~/.iii` stays and passes. In its own
/// process: the umask is process-wide.
#[cfg(target_os = "linux")]
#[test]
fn a_fresh_home_under_umask_002_gets_private_adapter_folders() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    if !forked("a_fresh_home_under_umask_002_gets_private_adapter_folders") {
        return;
    }
    nix::sys::stat::umask(nix::sys::stat::Mode::from_bits_truncate(0o002));
    let mode = |p: &Path| std::fs::metadata(p).unwrap().mode() & 0o7777;
    let (_t, root) = root();
    let file = root.join("f");
    private(&file);
    let fresh = root.join("fresh");
    fixture::directory(&fresh);
    let vms = WorkerVms::in_home(&fresh, Some("project".into()), vec![root.clone()]);
    let seal = reserve(&vms, &root, "seal", &file).unwrap();
    let base = fresh.join(".iii/sandbox/workers");
    for dir in [
        fresh.join(".iii"),
        fresh.join(".iii/sandbox"),
        base.clone(),
        base.join(".sealed-instances-v1"),
        base.join(vm_id("seal")),
    ] {
        assert_eq!(mode(&dir), 0o700, "{}", dir.display());
    }
    drop(seal);
    let lax = root.join("lax");
    std::fs::create_dir_all(lax.join(".iii/sandbox/workers")).unwrap();
    for dir in [".iii", ".iii/sandbox", ".iii/sandbox/workers"] {
        let dir = lax.join(dir);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o775)).unwrap();
    }
    let vms = WorkerVms::in_home(&lax, Some("project".into()), vec![root.clone()]);
    let seal = reserve(&vms, &root, "seal", &file).unwrap();
    assert_eq!(mode(&lax.join(".iii")), 0o775);
    assert_eq!(mode(&lax.join(".iii/sandbox")), 0o700);
    assert_eq!(mode(&lax.join(".iii/sandbox/workers")), 0o700);
    drop(seal);
}

/// L1: faults of the adapter's own state are not grant refusals: S216 for a
/// damaged ledger, S300 for the rest, never the BuildDirRefused a sealed
/// start reports as S501.
#[cfg(target_os = "linux")]
#[test]
fn adapter_state_faults_are_not_grant_refusals() {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let (_t, root) = root();
    let file = root.join("f");
    private(&file);
    let vms = manager(&root);
    let seals = vms.base.join(".sealed-write-claims-v1");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&seals)
        .unwrap();
    std::fs::set_permissions(&seals, std::fs::Permissions::from_mode(0o750)).unwrap();
    let e = ledger::seals(&vms.base).err().unwrap();
    assert!(
        matches!(&e, SandboxError::FsIo(m) if m == "untrusted mount ledger directory"),
        "{e}"
    );
    // Review M4: the state folder proof sets it to 0700 first.
    drop(reserve(&vms, &root, "a", &file).unwrap());
    let mode = std::fs::metadata(&seals).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode, 0o700);
    std::fs::remove_dir(&seals).unwrap();
    let legacy = vms.base.join(".sealed-write-reservation");
    std::fs::write(&legacy, b"").unwrap();
    let e = reserve(&vms, &root, "a", &file).err().unwrap();
    assert!(
        matches!(&e, SandboxError::BootFailed(m)
            if m == "legacy sealed reservation requires reconciliation"),
        "{e}"
    );
    std::fs::remove_file(&legacy).unwrap();
    vms.shutting_down.store(true, Ordering::Release);
    let e = reserve(&vms, &root, "a", &file).err().unwrap();
    assert!(
        matches!(&e, SandboxError::BootFailed(m) if m == "manager is shutting down"),
        "{e}"
    );
}

/// A shutdown while a reservation runs its audits (here: waits for
/// `claims`) refuses it under the final `slots`, and frees its key: the
/// shutdown stops only the preparations it found.
#[cfg(target_os = "linux")]
#[test]
fn a_shutdown_during_the_audits_refuses_the_reservation() {
    let (_t, root) = root();
    let file = root.join("f");
    private(&file);
    let vms = manager(&root);
    let id = vm_id("late");
    std::thread::scope(|s| {
        let claims = vms.claims.lock().unwrap();
        let run = s.spawn(|| reserve(&vms, &root, "late", &file).map(drop));
        while !vms.slots().contains_key(&id) {
            std::thread::yield_now();
        }
        vms.shutting_down.store(true, Ordering::Release);
        drop(claims);
        let e = run.join().unwrap().unwrap_err();
        assert!(
            matches!(&e, SandboxError::BootFailed(m) if m == "manager is shutting down"),
            "{e}"
        );
    });
    assert!(!vms.slots().contains_key(&id));
    assert!(ledger::seals(&vms.base).unwrap().is_empty());
}

/// Rev 3.6d: builds take the same state folder. One under a folder others
/// can write without the sticky bit is refused with the state folder's own
/// error, not S501, for a build as for a sealed write.
#[cfg(target_os = "linux")]
#[test]
fn an_open_folder_above_the_state_refuses_builds_and_seals() {
    use std::os::unix::fs::PermissionsExt;
    let (_t, root) = root();
    let file = root.join("f");
    private(&file);
    let open = root.join("open");
    fixture::directory(&open);
    let vms = WorkerVms::in_home(&open, Some("project".into()), vec![root.clone()]);
    let held = reserve(&vms, &root, "held", &file).unwrap();
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
    let expected = "adapter state folder refused: a folder above `~/.iii` is writable by others \
                    without the sticky bit; check its contents, then chmod o-w";
    let refused = build(&vms, "project", "b", &root.join("out"))
        .err()
        .unwrap();
    assert!(matches!(refused, SandboxError::StateFolderRefused(_)));
    assert_eq!(refused.to_string(), expected);
    let refused = reserve(&vms, &root, "seal", &file).err().unwrap();
    assert!(matches!(refused, SandboxError::StateFolderRefused(_)));
    assert_eq!(refused.to_string(), expected);
    // Review L7: a release and a destroy never fail on the host folder rule.
    // The release locks the descriptor its marker holds (review L4) and walks
    // no path, so this line passed before L7 too: it pins that. The destroys
    // below are what L7 changed.
    held.marker().release().unwrap();
    drop(held);
    let destroy = |key: &str| {
        vms.destroy(crate::worker_vm::WorkerDestroyRequest {
            auth: "project".into(),
            state_key: key.into(),
            prune: true,
        })
    };
    destroy("held").unwrap();
    destroy("other").unwrap();
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o700)).unwrap();
}

/// A record at `base` for `vm` with `scopes` synthetic witnesses, padded
/// with `pad` spaces, as a manager would store it.
#[cfg(target_os = "linux")]
fn stored_record(base: &Path, vm: &str, scopes: usize, pad: usize) {
    let witness = r#"{"label":"/x","chain":[{"dev":1,"ino":2,"mount":3}]}"#;
    stored_record_with(base, vm, witness, scopes, pad);
}

/// As `stored_record`, with `witness` as each scope; returns the size.
#[cfg(target_os = "linux")]
fn stored_record_with(base: &Path, vm: &str, witness: &str, scopes: usize, pad: usize) -> usize {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let dir = base.join(".sealed-write-claims-v1");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&dir)
        .unwrap();
    let text = format!(
        r#"{{"version":1,"vm":"{vm}","generation":"{}","start":1,"scopes":[{}]}}{}"#,
        uuid::Uuid::new_v4(),
        vec![witness; scopes].join(","),
        " ".repeat(pad)
    );
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.join(vm))
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    text.len()
}

/// A record is read by its own count and size, not by this manager's
/// descriptor limit: 100 scopes read under a hard `RLIMIT_NOFILE` of 64,
/// also when the record is bigger than this manager's own ceiling. A record
/// larger than its count allows is refused.
#[cfg(target_os = "linux")]
#[test]
fn a_record_is_bounded_by_its_count_not_this_managers_limit() {
    if !forked("a_record_is_bounded_by_its_count_not_this_managers_limit") {
        return;
    }
    let (_t, root) = root();
    let base = root.join("control");
    stored_record(&base, &"a".repeat(32), 100, 0);
    let low = libc::rlimit {
        rlim_cur: 64,
        rlim_max: 64,
    };
    // SAFETY: lowers this forked test process's own limit.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &low) }, 0);
    assert!(scope_limit() < 100);
    let records = ledger::seals(&base).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(
        records.into_iter().next().unwrap().scopes().unwrap().len(),
        100
    );
    // Bigger than this manager's ceiling, within its own count's: read.
    let row = format!(r#"{{"dev":{m},"ino":{m},"mount":{m}}}"#, m = u64::MAX);
    let chain = vec![row.as_str(); 2048].join(",");
    let long = format!(r#"{{"label":"/{}","chain":[{chain}]}}"#, "x".repeat(4000));
    let size = stored_record_with(&base, &"c".repeat(32), &long, 100, 0);
    assert!(size > ledger::ceiling_for(scope_limit()), "{size}");
    assert!(size <= ledger::ceiling_for(100), "{size}");
    let records = ledger::seals(&base).unwrap();
    assert_eq!(records.len(), 2);
    stored_record(&base, &"b".repeat(32), 0, 200 * 1024);
    let refused = ledger::seals(&base).err().unwrap();
    assert!(
        matches!(&refused, SandboxError::FsIo(m)
            if m.starts_with("mount claim record larger than its count: `")),
        "{refused}"
    );
}

/// Another manager's recorded scope that this manager's roots do not admit:
/// the refusal names no path of the other run.
#[cfg(target_os = "linux")]
#[test]
fn a_scope_outside_this_managers_roots_is_refused_without_its_path() {
    let (_t, root) = root();
    fixture::directory(root.join("a"));
    fixture::directory(root.join("other"));
    let vms = manager(&root);
    let held = reserve(&vms, &root, "first", &root.join("a")).unwrap();
    let other = WorkerVms::new(
        root.join("control"),
        Some("project".into()),
        vec![root.join("other")],
    );
    let refused = build(&other, "project", "b", &root.join("other/out"))
        .err()
        .unwrap();
    assert!(
        matches!(&refused, SandboxError::BuildDirRefused(m)
            if m == "a recorded writable scope is not under this adapter's host roots"),
        "{refused}"
    );
    assert!(!refused.to_string().contains(root.to_str().unwrap()));
    drop(held);
}

/// A reservation holds `slots` only to reserve the key, not while it waits
/// for the claims lock or runs its audits: the key shows as preparing and
/// `slots` is free meanwhile. A refused reservation leaves no slot.
#[cfg(target_os = "linux")]
#[test]
fn a_reservation_frees_the_slots_while_it_runs() {
    let (_t, root) = root();
    fixture::directory(root.join("a"));
    let vms = manager(&root);
    let vm = vm_id("k");
    let claims = vms.claims.lock().unwrap();
    std::thread::scope(|s| {
        let reserving = s.spawn(|| reserve(&vms, &root, "k", &root.join("a")).map(drop));
        let deadline = std::time::Instant::now() + HANG;
        loop {
            assert!(std::time::Instant::now() < deadline, "slots held");
            if let Ok(slots) = vms.slots.try_lock()
                && matches!(slots.get(&vm), Some(Slot::Preparing(..)))
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(matches!(
            reserve(&vms, &root, "k", &root.join("a")).map(drop),
            Err(SandboxError::StateBusy { .. })
        ));
        drop(claims);
        reserving.join().unwrap().unwrap();
    });
    assert!(vms.slots().get(&vm).is_none());
    // Refused (the adapter state as a writable scope): no slot is left.
    let control = root.join("control");
    assert!(reserve(&vms, &root, "k", &control).is_err());
    assert!(vms.slots().get(&vm).is_none());
}
