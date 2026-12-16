// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;

fn id(path: &Path) -> ObjectIdentity {
    let meta = std::fs::metadata(path).unwrap();
    (meta.dev(), meta.ino())
}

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
fn admit(path: &Path, policy: &FolderPolicy) -> Result<ObjectIdentity, Refusal> {
    admit_folder(path.to_str().unwrap(), policy).map(|(_, id)| id)
}

#[test]
fn an_existing_directory_under_a_root_is_pinned() {
    let h = host();
    let policy = FolderPolicy {
        roots: vec![id(&h.root)],
        reserved: vec![id(&h.root.join("state"))],
        reserved_paths: vec![h.root.join("state")],
    };
    for path in [h.root.join("a/b"), h.root.join("a"), h.root.clone()] {
        let (pin, got) = admit_folder(path.to_str().unwrap(), &policy).unwrap();
        assert_eq!(got, id(&path));
        assert_eq!(identity(&pin).unwrap(), got);
    }
    // A root that holds a reserved object is admitted: the proxy hides it.
    assert!(admit(&h.root, &policy).is_ok());
    // Nested folders pass one by one; `admit_folders` checks a run's overlap.
    assert!(
        admit(&h.root.join("a"), &policy).is_ok() && admit(&h.root.join("a/b"), &policy).is_ok()
    );
}

#[test]
fn every_refusal_has_its_reason() {
    let h = host();
    let other = tempfile::tempdir().unwrap();
    let policy = FolderPolicy {
        roots: vec![id(&h.root)],
        reserved: vec![id(&h.root.join("state"))],
        reserved_paths: vec![h.root.join("state")],
    };
    let r = |p: PathBuf| admit(&p, &policy).unwrap_err();
    assert_eq!(r(PathBuf::from("/")), Refusal::Root);
    assert_eq!(r(h.root.join(".iii")), Refusal::ComposeName);
    assert_eq!(r(h.root.join(".iii/x")), Refusal::ComposeName);
    assert_eq!(r(h.root.join(".III")), Refusal::ComposeName);
    // The proxy's rule: trailing `.` and ` ` are dropped first.
    for name in [".iii.", ".iii ", ".III. .", ".iii../x"] {
        assert_eq!(r(h.root.join(name)), Refusal::ComposeName, "{name}");
    }
    assert_eq!(r(h.root.join("state")), Refusal::Reserved);
    assert_eq!(r(h.root.join("state/inner")), Refusal::Reserved);
    assert_eq!(r(h.root.join("link")), Refusal::Symlink);
    assert_eq!(r(h.root.join("link/b")), Refusal::Symlink);
    assert_eq!(r(h.root.join("absent")), Refusal::Missing);
    assert_eq!(r(h.root.join("file")), Refusal::NotADirectory);
    assert_eq!(
        r(other.path().canonicalize().unwrap()),
        Refusal::OutsideRoots
    );
    assert_eq!(r(PathBuf::from("a/b")), Refusal::NotPlain);
    assert_eq!(r(h.root.join("a/../a")), Refusal::NotPlain);
    let text = Refusal::OutsideRoots.error("/x").to_string();
    assert!(
        text.contains("/x") && text.contains("III_SANDBOX_HOST_ROOTS"),
        "{text}"
    );
}

#[test]
fn a_host_root_is_matched_by_identity_not_spelling() {
    let h = host();
    // The configured root is a symlink: the real path is still under it.
    let alias = h.root.parent().unwrap().join("alias");
    std::os::unix::fs::symlink(&h.root, &alias).unwrap();
    let vms = WorkerVms::new(h.root.join("base"), None, vec![alias.clone()]);
    let policy = vms.folder_policy().unwrap();
    assert!(admit(&h.root.join("a"), &policy).is_ok());
    // The path itself must not use the symlink: it is not under the root.
    assert_eq!(admit(&alias.join("a"), &policy), Err(Refusal::OutsideRoots));
}

/// Rev 3.3: no existence oracle. Until the walk is under a host root, every
/// failure is `OutsideRoots`; under it, each failure keeps its reason.
#[test]
fn outside_the_roots_every_refusal_is_the_same() {
    let h = host();
    let policy = FolderPolicy {
        roots: vec![id(&h.root.join("a"))],
        reserved: vec![id(&h.root.join("state"))],
        reserved_paths: vec![h.root.join("state")],
    };
    for path in ["absent", "absent/x", "file", "state", "state/inner", "link"] {
        assert_eq!(
            admit(&h.root.join(path), &policy),
            Err(Refusal::OutsideRoots),
            "{path}"
        );
    }
    assert_eq!(
        admit(&h.root.join("a/absent"), &policy),
        Err(Refusal::Missing)
    );
    assert!(admit(&h.root.join("a/b"), &policy).is_ok());
}

#[test]
fn the_policy_reserves_the_adapter_base_and_the_exact_project() {
    let h = host();
    let exact = h.root.join("exact");
    std::fs::create_dir(&exact).unwrap();
    let vms = WorkerVms::new(h.root.join("base"), None, vec![h.root.clone()]);
    let reserved = vms.folder_policy().unwrap().reserved;
    assert!(reserved.contains(&id(&h.root.join("base"))));
    assert!(!reserved.contains(&id(&exact)));
    let vms = vms
        .with_exact_placement(File::open(&exact).unwrap(), exact.clone())
        .unwrap();
    let policy = vms.folder_policy().unwrap();
    assert!(policy.reserved.contains(&id(&exact)));
    assert_eq!(admit(&exact, &policy), Err(Refusal::Reserved));
    assert_eq!(admit(&h.root.join("base"), &policy), Err(Refusal::Reserved));
}

#[test]
fn folders_are_admitted_in_order_with_their_modes_all_or_none() {
    let h = host();
    let vms = WorkerVms::new(h.root.join("base"), None, vec![h.root.clone()]);
    let mount = |p: &str, read_only| SealMount {
        host_path: h.root.join(p).to_string_lossy().into_owned(),
        guest_path: format!("/in/{p}"),
        kind: SealMountKind::Directory,
        read_only,
    };
    let (a, b) = (mount("a/b", false), mount("a", true));
    let (folders, reserved) = vms.admit_folders(&[&a, &b]).unwrap();
    let got: Vec<_> = folders.iter().map(|f| (f.identity, f.read_only)).collect();
    assert_eq!(
        got,
        [
            (id(&h.root.join("a/b")), false),
            (id(&h.root.join("a")), true)
        ]
    );
    assert!(reserved.contains(&id(&h.root.join("base"))));
    let bad = mount("absent", true);
    let error = vms.admit_folders(&[&a, &bad]).err().unwrap();
    assert!(matches!(error, SandboxError::SourceRejected(m) if m.contains("does not exist")));
    let file = SealMount {
        kind: SealMountKind::File,
        ..mount("file", true)
    };
    assert!(matches!(
        vms.admit_folders(&[&file]),
        Err(SandboxError::InvalidRequest(_))
    ));
}

/// Rev 3.1: a writable root must not hold iii state outside a `.iii` folder.
#[test]
fn a_writable_folder_must_not_hold_iii_state_outside_iii() {
    let h = host();
    let mount = |read_only| SealMount {
        host_path: h.root.to_string_lossy().into_owned(),
        guest_path: "/in".into(),
        kind: SealMountKind::Directory,
        read_only,
    };
    let (rw, ro) = (mount(false), mount(true));
    // The adapter state at `root/base`: no `.iii` part on the way.
    let vms = WorkerVms::new(h.root.join("base"), None, vec![h.root.clone()]);
    let refused = vms.admit_folders(&[&rw]).err().unwrap();
    assert!(
        matches!(&refused, SandboxError::BoundaryUnavailable(m) if m.contains("must not contain iii state")),
        "{refused}"
    );
    assert!(vms.admit_folders(&[&ro]).is_ok());
    // Only under `x/.iii/`: the name rule protects it.
    let vms = WorkerVms::new(h.root.join("x/.iii/state"), None, vec![h.root.clone()]);
    assert!(vms.admit_folders(&[&rw]).is_ok());
    assert!(vms.admit_folders(&[&ro]).is_ok());
}

#[test]
fn an_open_reserved_object_is_found_by_the_identity_of_its_ancestors() {
    let h = host();
    let root = id(&h.root);
    let state = h.root.join("a/b");
    assert!(holds_open_reserved(root, std::slice::from_ref(&state)));
    assert!(holds_open_reserved(
        id(&h.root.join("a")),
        std::slice::from_ref(&state)
    ));
    // The object itself is not inside itself; a sibling does not hold it.
    assert!(!holds_open_reserved(
        id(&state),
        std::slice::from_ref(&state)
    ));
    assert!(!holds_open_reserved(
        id(&h.root.join("state")),
        std::slice::from_ref(&state)
    ));
    // A `.iii` part, the object's own name included, protects it.
    assert!(!holds_open_reserved(root, &[h.root.join(".iii/x")]));
    assert!(!holds_open_reserved(root, &[h.root.join(".iii")]));
}

/// Rev 3.2: only a writable outer folder refuses an overlap.
#[test]
fn a_writable_folder_must_not_contain_another_grant() {
    let h = host();
    std::fs::create_dir(h.root.join("c")).unwrap();
    let vms = WorkerVms::new(h.root.join("base"), None, vec![h.root.clone()]);
    let mount = |p: &str, read_only| SealMount {
        host_path: h.root.join(p).to_string_lossy().into_owned(),
        guest_path: format!("/in/{p}"),
        kind: SealMountKind::Directory,
        read_only,
    };
    let (rw, ro) = (|p| mount(p, false), |p| mount(p, true));
    let refused = [
        [rw("a"), ro("a/b")],
        [ro("a/b"), rw("a")],
        [rw("a"), rw("a/b")],
        [rw("a"), ro("a")],
        [ro("a"), rw("a")],
        [rw("a"), rw("a")],
    ];
    for run in &refused {
        let error = vms.admit_folders(&[&run[0], &run[1]]).err().unwrap();
        assert!(
            matches!(&error, SandboxError::BoundaryUnavailable(m) if m.contains("must not contain another grant")),
            "{error}"
        );
    }
    let allowed = [
        [ro("a"), ro("a/b")],
        [ro("a"), rw("a/b")],
        [ro("a"), ro("a")],
        [rw("a"), rw("c")],
        [ro("a/b"), rw("c")],
    ];
    for run in &allowed {
        assert!(vms.admit_folders(&[&run[0], &run[1]]).is_ok());
    }
}

/// Rev 3.2: the exact files are direct children of the exact project, so a
/// writable folder that holds the project holds an exact file.
#[test]
fn a_writable_folder_must_not_contain_an_exact_file() {
    let h = host();
    let project = h.root.join("a/b");
    let pin = |p: &Path| File::open(p).unwrap();
    let line = |p: &Path| lineage(&pin(p)).unwrap();
    let (exact, outer) = (line(&project), vec![line(&h.root.join("a"))]);
    assert_eq!(
        exact[..3],
        [id(&project), id(&h.root.join("a")), id(&h.root)]
    );
    assert_eq!(exact.last(), Some(&id(Path::new("/"))));
    assert_eq!(
        writable_overlap(&outer, &[true], Some(&exact)),
        Some((0, None))
    );
    assert_eq!(writable_overlap(&outer, &[false], Some(&exact)), None);
    let sibling = vec![line(&h.root.join("state"))];
    assert_eq!(writable_overlap(&sibling, &[true], Some(&exact)), None);
    // Through the manager: the writable folder is refused, the read-only one
    // is admitted.
    let vms = WorkerVms::new(h.root.join("x/.iii/base"), None, vec![h.root.clone()])
        .with_exact_placement(pin(&project), project.clone())
        .unwrap();
    let mount = |read_only| SealMount {
        host_path: h.root.join("a").to_string_lossy().into_owned(),
        guest_path: "/in".into(),
        kind: SealMountKind::Directory,
        read_only,
    };
    let refused = vms.admit_folders(&[&mount(false)]).err().unwrap();
    assert!(
        matches!(&refused, SandboxError::BoundaryUnavailable(m)
            if m.contains("must not contain another grant (the exact files)")),
        "{refused}"
    );
    assert!(vms.admit_folders(&[&mount(true)]).is_ok());
}

/// Rev 3.2 and 3.3: each refused file system by its magic, with a typed text
/// that names the guest path and the file system, never the host path.
#[test]
fn file_systems_with_unstable_names_or_identities_are_refused() {
    use nix::sys::statfs::{BTRFS_SUPER_MAGIC, EXT4_SUPER_MAGIC, TMPFS_MAGIC, XFS_SUPER_MAGIC};
    let refused = [
        (0x4d44, "vfat/msdos"),
        (0x2011_BAB0, "exfat"),
        (0xFF53_4D42, "cifs"),
        (0x517B, "smb"),
        (0xFE53_4D42, "smb2"),
        (0x5346_544E, "ntfs"),
        (0x7366_746E, "ntfs3"),
        (0x6573_5546, "fuse"),
    ];
    for (magic, name) in refused {
        let error = check_filesystem("/data/in", FsType(magic)).unwrap_err();
        assert!(matches!(error, SandboxError::BoundaryUnavailable(_)));
        assert_eq!(
            error.to_string(),
            SandboxError::BoundaryUnavailable(format!(
                "folder /data/in: filesystem {name} is not supported \
                 (names and identities are not stable)"
            ))
            .to_string()
        );
    }
    assert_eq!(MSDOS_SUPER_MAGIC, FsType(0x4d44));
    for kind in [
        EXT4_SUPER_MAGIC,
        TMPFS_MAGIC,
        BTRFS_SUPER_MAGIC,
        XFS_SUPER_MAGIC,
    ] {
        assert!(check_filesystem("/data/in", kind).is_ok());
    }
    // Through the manager: the pin's own file system is checked, and a
    // refusal would name only the guest path.
    let h = host();
    let kind = nix::sys::statfs::fstatfs(File::open(&h.root).unwrap())
        .unwrap()
        .filesystem_type();
    assert!(check_filesystem("/in", kind).is_ok());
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
