// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;

struct Host {
    _dir: tempfile::TempDir,
    root: PathBuf,
}
/// A host root with `a/b`, a reserved `state`, a file, a symlink to `a`,
/// and a `.iii`.
fn host() -> Host {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("root");
    std::fs::create_dir_all(root.join("a/b")).unwrap();
    std::fs::create_dir_all(root.join("state/inner")).unwrap();
    std::fs::create_dir_all(root.join(".iii/x")).unwrap();
    std::fs::write(root.join("file"), b"x").unwrap();
    std::os::unix::fs::symlink(root.join("a"), root.join("link")).unwrap();
    Host { _dir: dir, root }
}
#[test]
fn the_exact_placement_is_its_own_root_only() {
    let h = host();
    let (a, b) = (h.root.join("a"), h.root.join("a/b"));
    let vms = || WorkerVms::new(h.root.join("base"), None, vec![h.root.clone()]);
    let placed = vms()
        .with_exact_placement(File::open(&a).unwrap(), a.clone())
        .unwrap();
    assert_eq!(placed.exact_root.as_deref(), Some(a.as_path()));
    assert!(placed.has_exact_project());
    assert!(!vms().has_exact_project());
    let other = vms().with_exact_placement(File::open(&b).unwrap(), a.clone());
    assert_eq!(
        other.err().map(|e| e.kind()),
        Some(io::ErrorKind::PermissionDenied)
    );
    // A root names an absolute path of ordinary names only.
    let relative = a.strip_prefix("/").unwrap().to_owned();
    assert!(
        vms()
            .with_exact_placement(File::open(&a).unwrap(), relative)
            .is_err()
    );
    assert!(
        vms()
            .with_exact_placement(File::open(&a).unwrap(), h.root.join("a/b/.."))
            .is_err()
    );
}
