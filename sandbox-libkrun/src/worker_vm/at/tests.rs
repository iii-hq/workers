// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
use std::path::{Path, PathBuf};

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
    assert_eq!(unused_name(&dir, "a").unwrap(), "a");
    std::fs::write(t.path().join("a"), b"").unwrap();
    std::os::unix::fs::symlink("/nowhere", t.path().join("a.1")).unwrap();
    assert_eq!(unused_name(&dir, "a").unwrap(), "a.2");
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
