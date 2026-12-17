// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
use std::cell::Cell;
use std::path::{Path, PathBuf};

thread_local! {
    /// The error `rename_new` gives on this thread, for a filesystem that
    /// refuses its flag.
    pub(crate) static NO_FLAG: Cell<Option<i32>> = const { Cell::new(None) };
}

/// Every path under `dir` with its bytes (`None` for a folder or a link).
pub(crate) fn listing(dir: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let mut out = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        let m = std::fs::symlink_metadata(&path).unwrap();
        if m.is_dir() {
            out.push((path.clone(), None));
            out.extend(listing(&path));
        } else if m.is_file() {
            out.push((path.clone(), Some(std::fs::read(&path).unwrap())));
        } else {
            out.push((path, None));
        }
    }
    out
}

/// A link at any level goes itself; its target and what is in it stay.
#[test]
fn remove_never_follows_a_link() {
    let t = crate::worker_vm::state_dir::private_tempdir();
    let outside = t.path().join("outside");
    std::fs::create_dir_all(outside.join("deep")).unwrap();
    std::fs::write(outside.join("file"), b"keep").unwrap();
    std::fs::write(outside.join("deep/file"), b"keep too").unwrap();
    let before = listing(&outside);
    let base = t.path().join("base");
    std::fs::create_dir_all(base.join("tree/inner")).unwrap();
    std::os::unix::fs::symlink(&outside, base.join("link")).unwrap();
    std::os::unix::fs::symlink(&outside, base.join("tree/link")).unwrap();
    std::os::unix::fs::symlink(outside.join("file"), base.join("tree/inner/file")).unwrap();
    let dir = File::open(&base).unwrap();
    remove(&dir, OsStr::new("link")).unwrap();
    remove(&dir, OsStr::new("tree")).unwrap();
    remove(&dir, OsStr::new("missing")).unwrap();
    assert!(names(&dir).unwrap().is_empty());
    assert_eq!(listing(&outside), before);
}

#[test]
fn unused_name_takes_the_first_free_suffix() {
    let t = crate::worker_vm::state_dir::private_tempdir();
    let dir = File::open(t.path()).unwrap();
    assert_eq!(unused_name_from(&dir, "a", 0).unwrap(), ("a".into(), 0));
    std::fs::write(t.path().join("a"), b"").unwrap();
    std::os::unix::fs::symlink("/nowhere", t.path().join("a.1")).unwrap();
    assert_eq!(unused_name_from(&dir, "a", 0).unwrap(), ("a.2".into(), 2));
}

/// A move never replaces a name: a taken one fails with EEXIST, and
/// `move_to_unused` goes on to the next free name.
#[test]
fn a_move_never_replaces_a_name() {
    let t = crate::worker_vm::state_dir::private_tempdir();
    let dir = File::open(t.path()).unwrap();
    std::fs::write(t.path().join("from"), b"moved").unwrap();
    std::fs::write(t.path().join("kept"), b"there").unwrap();
    let taken = rename_new(&dir, OsStr::new("from"), &dir, OsStr::new("kept")).unwrap_err();
    assert_eq!(taken.raw_os_error(), Some(libc::EEXIST));
    assert_eq!(
        move_to_unused(&dir, OsStr::new("from"), &dir, "kept").unwrap(),
        "kept.1"
    );
    assert_eq!(std::fs::read(t.path().join("kept")).unwrap(), b"there");
    assert_eq!(std::fs::read(t.path().join("kept.1")).unwrap(), b"moved");
}

/// Review: a name taken between `unused_name_from` and the move is skipped, and
/// the search goes on from the next suffix; a name always taken stops after
/// `MOVE_TRIES` tries with EEXIST.
#[test]
fn a_name_taken_before_the_move_is_skipped() {
    let t = crate::worker_vm::state_dir::private_tempdir();
    let dir = File::open(t.path()).unwrap();
    std::fs::write(t.path().join("from"), b"moved").unwrap();
    let mut planted = Vec::new();
    let to = move_to_unused_with(&dir, OsStr::new("from"), &dir, "kept", |to| {
        if planted.is_empty() {
            std::fs::write(t.path().join(to), b"planted").unwrap();
        }
        planted.push(to.to_string());
    })
    .unwrap();
    assert_eq!(
        (to.as_str(), planted.as_slice()),
        ("kept.1", &["kept".to_string(), "kept.1".to_string()][..])
    );
    assert_eq!(std::fs::read(t.path().join("kept")).unwrap(), b"planted");
    assert_eq!(std::fs::read(t.path().join("kept.1")).unwrap(), b"moved");

    std::fs::write(t.path().join("again"), b"stays").unwrap();
    let mut tries = 0;
    let e = move_to_unused_with(&dir, OsStr::new("again"), &dir, "full", |to| {
        tries += 1;
        std::fs::write(t.path().join(to), b"planted").unwrap();
    })
    .unwrap_err();
    assert_eq!((e.raw_os_error(), tries), (Some(libc::EEXIST), MOVE_TRIES));
    assert_eq!(std::fs::read(t.path().join("again")).unwrap(), b"stays");
}

/// Review: where the filesystem refuses the no-replace flag (EINVAL on NFS,
/// ENOSYS, ENOTSUP), a file and a folder still move without replace, and
/// keep their names and bytes.
#[test]
fn a_move_without_the_flag_never_replaces() {
    for errno in [libc::EINVAL, libc::ENOSYS, libc::ENOTSUP] {
        let t = crate::worker_vm::state_dir::private_tempdir();
        let dir = File::open(t.path()).unwrap();
        std::fs::write(t.path().join("disk"), b"data").unwrap();
        std::fs::create_dir_all(t.path().join("root/bin")).unwrap();
        std::fs::write(t.path().join("root/bin/sh"), b"binary").unwrap();
        std::fs::write(t.path().join("disk.kept"), b"older").unwrap();
        std::fs::create_dir(t.path().join("root.kept")).unwrap();
        std::fs::write(t.path().join("root.kept/db"), b"rows").unwrap();
        NO_FLAG.with(|f| f.set(Some(errno)));
        let disk = move_to_unused(&dir, OsStr::new("disk"), &dir, "disk.kept");
        let root = move_to_unused(&dir, OsStr::new("root"), &dir, "root.kept");
        NO_FLAG.with(|f| f.set(None));
        assert_eq!(disk.unwrap(), "disk.kept.1", "{errno}");
        assert_eq!(root.unwrap(), "root.kept.1", "{errno}");
        assert!(!t.path().join("disk").exists() && !t.path().join("root").exists());
        assert_eq!(std::fs::read(t.path().join("disk.kept")).unwrap(), b"older");
        assert_eq!(
            std::fs::read(t.path().join("disk.kept.1")).unwrap(),
            b"data"
        );
        assert_eq!(
            std::fs::read(t.path().join("root.kept/db")).unwrap(),
            b"rows"
        );
        assert_eq!(
            std::fs::read(t.path().join("root.kept.1/bin/sh")).unwrap(),
            b"binary"
        );
    }
}

/// Review: in the fallback a folder replaces only the empty folder the move
/// made; a non-empty folder or a file there makes the move fail.
#[test]
fn a_folder_move_without_the_flag_replaces_no_entry() {
    let t = crate::worker_vm::state_dir::private_tempdir();
    let dir = File::open(t.path()).unwrap();
    std::fs::create_dir_all(t.path().join("root/bin")).unwrap();
    std::fs::create_dir(t.path().join("full")).unwrap();
    std::fs::write(t.path().join("full/db"), b"rows").unwrap();
    // The rename that follows the mkdirat, with a full folder in its place.
    assert!(nix::fcntl::renameat(&dir, "root", &dir, "full").is_err());
    std::fs::write(t.path().join("file"), b"data").unwrap();
    assert!(nix::fcntl::renameat(&dir, "root", &dir, "file").is_err());
    NO_FLAG.with(|f| f.set(Some(libc::EINVAL)));
    let taken = move_new(&dir, OsStr::new("root"), &dir, "full").unwrap_err();
    NO_FLAG.with(|f| f.set(None));
    assert_eq!(taken.raw_os_error(), Some(libc::EEXIST));
    assert_eq!(std::fs::read(t.path().join("full/db")).unwrap(), b"rows");
    assert_eq!(std::fs::read(t.path().join("file")).unwrap(), b"data");
    assert!(t.path().join("root/bin").is_dir());
}
