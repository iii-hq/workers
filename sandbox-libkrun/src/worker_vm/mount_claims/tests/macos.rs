// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The folder claims on APFS: other names for one folder, and the rules that
//! `sealed_start/folder/tests.rs` covers on Linux.

use super::*;

/// A start of `key` with the writable folder `dir` only.
fn folder_run<'a>(
    vms: &'a WorkerVms,
    root: &Path,
    key: &str,
    dir: &Path,
) -> Result<SealedWriteReservation<'a>, SandboxError> {
    let roots = [writable_root(&File::open(dir).unwrap()).unwrap()];
    let none = admit(root, &[]);
    let pins = ReservationPins::Direct(&none);
    vms.reserve_sealed_generation("project", key, pins, &[], &roots, None)
}

#[track_caller]
fn overlap<T>(result: Result<T, SandboxError>) {
    let error = result.err().expect("an overlap was admitted");
    assert_eq!(
        error.to_string(),
        "worker source rejected: a writable grant overlaps a live sealed run's writable grant"
    );
}

/// Smoke case for a deleted project: a gone build folder refuses only a run
/// whose writable folder would hold it, under every name of that folder:
/// another case, the data volume's own path, `/tmp`. `.iii` state is hidden
/// from the run in any case, so it is no overlap.
#[test]
fn a_gone_build_folder_is_compared_by_identity() {
    let (_t, root) = root();
    let vms = manager(&root);
    let tree = root.join("Tree");
    let side = root.join("side");
    fixture::directory(tree.join("Sub"));
    fixture::directory(&side);
    let data = |path: &Path| {
        let below = path.strip_prefix("/").unwrap();
        Path::new("/System/Volumes/Data").join(below)
    };
    assert!(data(&tree).is_dir(), "the test runs on the data volume");
    let mut inside = vec![tree.join("a/b"), tree.join("Sub/b"), data(&tree).join("a")];
    let mut apart = vec![
        tree.join(".iii/build"),
        tree.join(".III/build"),
        tree.join("Sub/.iii/x"),
        root.join("another-project/.iii/build"),
        PathBuf::from("/Volumes/no-such-volume/project/.iii/build"),
    ];
    if root.join("tree").is_dir() {
        inside.push(root.join("tree/a"));
        inside.push(root.join("TREE/sub/a"));
        apart.push(root.join("tree/.iii/build"));
    }
    for token in ["project", "an-earlier-session"] {
        for dir in &inside {
            record_with(&vms, "gone", dir, token);
            let e = folder_run(&vms, &root, "run", &tree).err();
            let e = e.unwrap_or_else(|| panic!("{} was admitted", dir.display()));
            assert_eq!(e.code().as_str(), "S505", "{e}");
            assert!(e.to_string().contains("in a writable folder"), "{e}");
            drop(folder_run(&vms, &root, "run", &side).unwrap());
        }
        for dir in &apart {
            record_with(&vms, "gone", dir, token);
            drop(folder_run(&vms, &root, "run", &tree).unwrap());
        }
    }
    // `/tmp` is a link to `/private/tmp`.
    let temporary = tempfile::tempdir_in("/tmp").unwrap();
    let named = Path::new("/tmp").join(temporary.path().file_name().unwrap());
    record_with(&vms, "gone", &named.join("a"), "project");
    let e = folder_run(&vms, &root, "run", temporary.path()).err();
    assert_eq!(e.unwrap().code().as_str(), "S505");
    drop(folder_run(&vms, &root, "run", &tree).unwrap());
}

/// A build of another VM makes no folder in a live run's writable folder,
/// also one that was gone when the run started, and a run takes no writable
/// folder around a recorded build folder.
#[test]
fn builds_and_writable_folders_do_not_overlap() {
    let (_t, root) = root();
    let vms = manager(&root);
    let notes = root.join("notes");
    let apart = root.join("apart");
    fixture::directory(&notes);
    fixture::directory(&apart);
    let out = |key: &str, dir: PathBuf| build(&vms, &scoped_auth_token("project", key), key, &dir);
    let live = folder_run(&vms, &root, "run", &notes).unwrap();
    overlap(out("b", notes.join("new/out")));
    assert!(!notes.join("new").exists());
    overlap(out("b", notes.clone()));
    overlap(out("b", root.clone()));
    drop(out("b", apart.join("out")).unwrap());
    drop(out("hidden", notes.join(".iii/out")).unwrap());
    drop(live);
    // The records of the two builds stay: one is hidden, one is apart.
    drop(folder_run(&vms, &root, "run", &notes).unwrap());
    overlap(folder_run(&vms, &root, "run", &apart));
    overlap(folder_run(&vms, &root, "run", &apart.join("out")));
}

/// A FIFO at a recorded build folder never blocks a start.
#[test]
fn a_fifo_is_no_folder() {
    let (_t, root) = root();
    let fifo = root.join("fifo");
    nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).unwrap();
    let (done, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send((
            FolderRoot::at(&fifo).is_none(),
            hinted_folder(&fifo).is_none(),
        ));
    });
    let wait = std::time::Duration::from_secs(10);
    assert_eq!(ended.recv_timeout(wait), Ok((true, true)));
}
