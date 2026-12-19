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
    // Folders above a state folder that `ensure` accepts, under any umask.
    let dir = crate::worker_vm::state_dir::private_tempdir();
    let root = dir.path().canonicalize().unwrap().join("root");
    std::fs::create_dir_all(root.join("a/b")).unwrap();
    std::fs::set_permissions(&root, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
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

/// `III_SANDBOX_PROJECT_ROOT`: folders and managed exact files only under
/// the project root, which must be a host root by identity.
#[test]
fn only_the_project_root_takes_folders_when_it_is_set() {
    let h = host();
    let packages = h.root.parent().unwrap().join("packages");
    std::fs::create_dir_all(packages.join("pkg/data")).unwrap();
    let roots = vec![h.root.clone(), packages.clone()];
    let vms = || WorkerVms::new(h.root.join("base"), None, roots.clone());
    // Unset: every host root, as before (the source check needs one root).
    let policy = vms().folder_policy().unwrap();
    assert!(admit(&packages.join("pkg/data"), &policy).is_ok());
    let vms = vms().with_project_root(Some(h.root.clone()));
    let policy = vms.folder_policy().unwrap();
    assert!(admit(&h.root.join("a/b"), &policy).is_ok());
    assert_eq!(
        admit(&packages.join("pkg/data"), &policy),
        Err(Refusal::OutsideRoots)
    );
    let text = Refusal::OutsideRoots.error("/x").to_string();
    assert!(text.contains("III_SANDBOX_PROJECT_ROOT"), "{text}");
    // A folder that is not a host root.
    for project in [h.root.join("a"), h.root.join("absent")] {
        let vms = WorkerVms::new(h.root.join("base"), None, roots.clone())
            .with_project_root(Some(project));
        let Err(error) = vms.folder_policy() else {
            panic!("a project root that is not a host root was used")
        };
        assert_eq!(
            error.to_string(),
            "worker source rejected: III_SANDBOX_PROJECT_ROOT is not a host root"
        );
    }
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

/// Review M2: the policy proves the state folder before it makes anything
/// there: a linked `~/.iii/sandbox` gets nothing in its target.
#[test]
fn the_policy_makes_nothing_through_a_linked_state_folder() {
    let t = crate::worker_vm::state_dir::private_tempdir();
    let home = t.path().canonicalize().unwrap();
    crate::worker_vm::state_dir::private_dirs(&home.join(".iii")).unwrap();
    crate::worker_vm::state_dir::private_dirs(&home.join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(home.join("elsewhere"), home.join(".iii/sandbox")).unwrap();
    let vms = WorkerVms::in_home(&home, None, vec![home.clone()]);
    assert!(matches!(
        vms.folder_policy(),
        Err(SandboxError::StateFolderRefused(_))
    ));
    assert_eq!(
        std::fs::read_dir(home.join("elsewhere")).unwrap().count(),
        0
    );
}

/// Round 4: the policy reserves the `.iii` of the home the adapter was made
/// with (`in_home`), not the one of `$HOME` now; `new` reserves no `.iii`.
#[test]
fn the_policy_reserves_the_iii_of_its_own_home() {
    let t = crate::worker_vm::state_dir::private_tempdir();
    let home = t.path().canonicalize().unwrap().join("home");
    crate::worker_vm::state_dir::private_dirs(&home.join(".iii")).unwrap();
    // A root apart from both homes: a root's own `.iii` is reserved too.
    let project = t.path().canonicalize().unwrap().join("project");
    crate::worker_vm::state_dir::private_dirs(&project).unwrap();
    let _env = crate::cli::test_support::TempHome::new();
    let now = dirs::home_dir()
        .unwrap()
        .canonicalize()
        .unwrap()
        .join(".iii");
    crate::worker_vm::state_dir::private_dirs(&now).unwrap();
    let reserved = WorkerVms::in_home(&home, None, vec![project.clone()])
        .folder_policy()
        .unwrap()
        .reserved;
    assert!(reserved.contains(&id(&home.join(".iii"))));
    assert!(!reserved.contains(&id(&now)));
    let reserved = WorkerVms::new(home.join("base"), None, vec![project])
        .folder_policy()
        .unwrap()
        .reserved;
    assert!(!reserved.contains(&id(&home.join(".iii"))));
    assert!(!reserved.contains(&id(&now)));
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

/// Rev 3.2 between kinds: a writable folder must not be, or hold, an exact
/// file's parent. The chain of the private placement is one such chain.
#[test]
fn a_writable_folder_must_not_contain_an_exact_file() {
    let h = host();
    std::fs::create_dir(h.root.join("c")).unwrap();
    let project = h.root.join("a/b");
    let line = |p: &Path| lineage(&File::open(p).unwrap()).unwrap();
    let exact = vec![line(&project)];
    assert_eq!(
        exact[0][..3],
        [id(&project), id(&h.root.join("a")), id(&h.root)]
    );
    assert_eq!(exact[0].last(), Some(&id(Path::new("/"))));
    let vms = WorkerVms::new(h.root.join("x/.iii/base"), None, vec![h.root.clone()]);
    let mount = |p: &str, read_only| SealMount {
        host_path: h.root.join(p).to_string_lossy().into_owned(),
        guest_path: format!("/in/{p}"),
        kind: SealMountKind::Directory,
        read_only,
    };
    let admitted = |mounts: &[SealMount]| {
        let refs: Vec<_> = mounts.iter().collect();
        vms.admit_folders(&refs).unwrap().0
    };
    // The parent itself, and a folder above it: refused when writable.
    for p in ["a/b", "a"] {
        let error = admitted(&[mount("c", false), mount(p, false)])
            .check_exact_overlap(&exact)
            .unwrap_err();
        assert!(
            matches!(&error, SandboxError::BoundaryUnavailable(m)
                if *m == format!("folder grant at guest path /in/{p}: a writable folder must \
                    not contain another grant (the exact files)")),
            "{error}"
        );
        assert!(!error.to_string().contains(h.root.to_str().unwrap()));
        assert!(
            admitted(&[mount(p, true)])
                .check_exact_overlap(&exact)
                .is_ok()
        );
    }
    // A sibling, a folder below the parent, and no exact file: allowed.
    assert!(
        admitted(&[mount("c", false), mount("state", false)])
            .check_exact_overlap(&exact)
            .is_ok()
    );
    std::fs::create_dir(project.join("d")).unwrap();
    assert!(
        admitted(&[mount("a/b/d", false)])
            .check_exact_overlap(&exact)
            .is_ok()
    );
    assert!(
        admitted(&[mount("a", false)])
            .check_exact_overlap(&[])
            .is_ok()
    );
}

/// Rev 3.4: an exact file by the folder walk, opened in its own mode, with
/// the chain of its parent and every directory above it.
#[test]
fn a_host_file_is_admitted_by_the_folder_walk() {
    let h = host();
    let policy = FolderPolicy {
        roots: vec![id(&h.root)],
        reserved: vec![id(&h.root.join("state"))],
        reserved_paths: vec![h.root.join("state")],
    };
    std::fs::write(h.root.join("a/f"), b"old").unwrap();
    let path = h.root.join("a/f");
    let file = admit_host_file(path.to_str().unwrap(), &policy, false).unwrap();
    assert_eq!(file.identity, id(&path));
    assert_eq!(
        file.chain[..3],
        [
            id(&h.root.join("a")),
            id(&h.root),
            id(h.root.parent().unwrap())
        ]
    );
    assert_eq!(file.chain.last(), Some(&id(Path::new("/"))));
    // Writes go to the real file.
    use std::os::unix::fs::FileExt;
    file.pin.write_at(b"new", 0).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
    let ro = admit_host_file(path.to_str().unwrap(), &policy, true).unwrap();
    assert!(ro.pin.write_at(b"x", 0).is_err());
}

/// Rev 3.4: every refusal of the folder walk, and the file's own: a symlink,
/// a hard link, a directory or special file, a reserved part, and any
/// failure before the walk is under a host root.
#[test]
fn a_host_file_refusal_has_its_reason() {
    let h = host();
    std::fs::write(h.root.join("a/f"), b"x").unwrap();
    std::fs::write(h.root.join("a/r"), b"x").unwrap();
    let policy = FolderPolicy {
        roots: vec![id(&h.root.join("a"))],
        reserved: vec![id(&h.root.join("a/b")), id(&h.root.join("a/r"))],
        reserved_paths: vec![h.root.join("a/b"), h.root.join("a/r")],
    };
    std::fs::write(h.root.join("a/b/f"), b"x").unwrap();
    std::fs::write(h.root.join("outside"), b"x").unwrap();
    std::fs::hard_link(h.root.join("a/f"), h.root.join("a/twin")).unwrap();
    std::os::unix::fs::symlink(h.root.join("a/f"), h.root.join("a/alias")).unwrap();
    nix::unistd::mkfifo(&h.root.join("a/pipe"), nix::sys::stat::Mode::S_IRWXU).unwrap();
    let r = |p: &str| {
        admit_host_file(h.root.join(p).to_str().unwrap(), &policy, true)
            .err()
            .unwrap()
    };
    assert_eq!(r("a/alias"), Refusal::Symlink);
    assert_eq!(r("a/twin"), Refusal::Linked);
    assert_eq!(r("a/f/x"), Refusal::NotADirectory);
    assert_eq!(r("a/r"), Refusal::Reserved);
    assert_eq!(r("a/b/f"), Refusal::Reserved);
    assert_eq!(r("a/b"), Refusal::NotAFile);
    assert_eq!(r("a/pipe"), Refusal::NotAFile);
    assert_eq!(r("a/missing"), Refusal::Missing);
    assert_eq!(r("a/.iii."), Refusal::ComposeName);
    // Outside the roots, the same refusal for a file, a missing file and a
    // reserved one.
    for p in ["outside", "missing", "state/inner/f", "link/f"] {
        assert_eq!(r(p), Refusal::OutsideRoots, "{p}");
    }
    assert_eq!(
        Refusal::Linked.file_error("/h/f").to_string(),
        SandboxError::SourceRejected("exact file /h/f has more than one name (a hard link)".into())
            .to_string()
    );
    assert_eq!(
        refuse_unstable("exact file /data/f", FsType(0x6573_5546))
            .unwrap_err()
            .to_string(),
        SandboxError::BoundaryUnavailable(
            "exact file /data/f: filesystem fuse is not supported \
             (names and identities are not stable)"
                .into()
        )
        .to_string()
    );
}

/// Rev 3.4 through the manager: in order, all or none; the run's file
/// system check; R9b for a scoped token; a host-kind `EligibleFiles` whose
/// chains are the files' parents.
#[test]
fn host_files_are_admitted_in_order_all_or_none() {
    let h = host();
    let vms = WorkerVms::new(h.root.join("base"), None, vec![h.root.clone()]);
    std::fs::write(h.root.join("a/f"), b"x").unwrap();
    std::fs::write(h.root.join("a/b/g"), b"x").unwrap();
    let file = |p: &str, read_only| SealMount {
        host_path: h.root.join(p).to_string_lossy().into_owned(),
        guest_path: format!("/data/{}", p.replace('/', "-")),
        kind: SealMountKind::File,
        read_only,
    };
    let files = [file("a/f", true), file("a/b/g", false)];
    let eligible = vms
        .admit_host_files(&files, MountAuthority::Project)
        .unwrap();
    assert!(eligible.is_host());
    let modes: Vec<_> = eligible.slots().map(|(i, mode, _)| (i, mode)).collect();
    assert_eq!(
        modes,
        [
            (0, iii_filesystem::GrantMode::ReadOnly),
            (1, iii_filesystem::GrantMode::ReadWrite)
        ]
    );
    assert_eq!(eligible.chains()[0][0], id(&h.root.join("a")));
    assert_eq!(eligible.chains()[1][0], id(&h.root.join("a/b")));
    // R9b: a scoped token never grants a writable file.
    assert!(matches!(
        vms.admit_host_files(&files, MountAuthority::Scoped),
        Err(SandboxError::ScopeRefused(_))
    ));
    assert!(
        vms.admit_host_files(&files[..1], MountAuthority::Scoped)
            .is_ok()
    );
    // One refusal refuses the run.
    let bad = [file("a/f", true), file("a/missing", true)];
    let error = vms
        .admit_host_files(&bad, MountAuthority::Project)
        .err()
        .unwrap();
    assert!(
        matches!(&error, SandboxError::SourceRejected(m) if m.contains("does not exist")),
        "{error}"
    );
    // The adapter state is reserved.
    std::fs::write(h.root.join("base/f"), b"x").unwrap();
    assert!(
        vms.admit_host_files(&[file("base/f", true)], MountAuthority::Project)
            .is_err()
    );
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
        assert!(matches!(error, SandboxError::UnsupportedFilesystem(_)));
        assert_eq!(
            error.to_string(),
            SandboxError::BoundaryUnavailable(format!(
                "folder grant at guest path /data/in: filesystem {name} is not supported \
                 (names and identities are not stable)"
            ))
            .to_string()
        );
    }
    assert_eq!(nix::sys::statfs::MSDOS_SUPER_MAGIC, FsType(0x4d44));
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

/// F18 (smoke case 82): an unstable file system keeps its S305 code and its
/// text, and its `fix_note` names its own remedy (another file system), not
/// the boundary one (/dev/kvm, the root step), which cannot help.
#[test]
fn an_unstable_file_system_names_its_own_remedy() {
    let cases = [
        (
            check_filesystem("/data/in", FsType(0x2011_BAB0)).unwrap_err(),
            "boundary unavailable: folder grant at guest path /data/in: filesystem exfat \
             is not supported (names and identities are not stable)",
        ),
        (
            refuse_unstable("exact file /data/f", FsType(0x6573_5546)).unwrap_err(),
            "boundary unavailable: exact file /data/f: filesystem fuse is not supported \
             (names and identities are not stable)",
        ),
    ];
    for (error, message) in cases {
        let p = error.to_payload();
        assert_eq!(p["code"], "S305", "{p}");
        assert_eq!(p["type"], "platform", "{p}");
        assert_eq!(p["message"], message, "{p}");
        let note = p["fix_note"].as_str().unwrap();
        assert!(
            note.contains("put the granted folder or file on a file system"),
            "{note}"
        );
        assert!(!note.contains("pick a boundary"), "{note}");
        assert!(!note.contains("iii-jail install"), "{note}");
    }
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

/// R7 rev 3, no caps: a file and a folder 70 folders deep, and a writable
/// folder with 20,000 entries and a nested `.iii`, are admitted. The proxy
/// hides the nested `.iii` (`folder_proxy::view_tests`).
#[test]
fn deep_and_big_grants_are_admitted() {
    let h = host();
    let parts: Vec<String> = (0..70).map(|i| format!("d{i}")).collect();
    let deep = h.root.join("a").join(parts.join("/"));
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("f"), b"x").unwrap();
    let big = h.root.join("big");
    std::fs::create_dir_all(big.join("x/.iii")).unwrap();
    for i in 0..20_000 {
        std::fs::write(big.join(format!("f{i}")), b"").unwrap();
    }
    let vms = WorkerVms::new(h.root.join("base"), None, vec![h.root.clone()]);
    let file = SealMount {
        host_path: deep.join("f").to_string_lossy().into_owned(),
        guest_path: "/data/f".into(),
        kind: SealMountKind::File,
        read_only: false,
    };
    let start = std::time::Instant::now();
    assert!(
        vms.admit_host_files(&[file], MountAuthority::Project)
            .is_ok()
    );
    let folder = |path: &Path, guest: &str| SealMount {
        host_path: path.to_string_lossy().into_owned(),
        guest_path: guest.into(),
        kind: SealMountKind::Directory,
        read_only: false,
    };
    let (folders, _) = vms
        .admit_folders(&[&folder(&deep, "/deep"), &folder(&big, "/big")])
        .unwrap();
    assert_eq!(folders.len(), 2);
    let took = start.elapsed();
    // A hang guard only: a loaded runner is slow.
    assert!(took < std::time::Duration::from_secs(20), "{took:?}");
}

/// A provisioned placement in /dev/shm with the writable file `b`, outside
/// the host roots; the roots (with the folder `notes`) and the adapter
/// state in /tmp, on another device.
struct Placed {
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    placement: PathBuf,
    host: PathBuf,
    roots: PathBuf,
    vms: WorkerVms,
}

fn placed() -> Placed {
    use crate::worker_vm::mount_claims;
    use std::os::unix::fs::PermissionsExt;
    let private = |dir: &str| {
        tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in(dir)
            .unwrap()
    };
    let (shm, tmp) = (private("/dev/shm"), private("/tmp"));
    let placement = shm.path().canonicalize().unwrap();
    let host = tmp.path().canonicalize().unwrap();
    owner_only(&placement.join("b"));
    let roots = host.join("roots");
    mount_claims::fixture::directory(roots.join("notes"));
    mount_claims::fixture::directory(host.join("base"));
    let vms = WorkerVms::new(
        host.join("base"),
        Some("project".into()),
        vec![roots.clone()],
    )
    .with_exact_placement(File::open(&placement).unwrap(), placement.clone())
    .unwrap();
    Placed {
        _dirs: (shm, tmp),
        placement,
        host,
        roots,
        vms,
    }
}

fn owner_only(path: &Path) {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap();
}

fn grant(path: &Path, guest: &str, kind: SealMountKind) -> SealMount {
    SealMount {
        host_path: path.to_string_lossy().into_owned(),
        guest_path: guest.into(),
        kind,
        read_only: false,
    }
}

/// The placement's writable file `b`, pinned and locked.
fn placement_files(p: &Placed) -> EligibleFiles {
    use crate::sealed::mounts::ProjectMountRoot;
    crate::sealed::mounts::mediated::tests::block(EligibleFiles::admit(
        &ProjectMountRoot::open(&p.placement).unwrap(),
        Some(&File::open(&p.placement).unwrap()),
        &[grant(
            &p.placement.join("b"),
            "/data/b",
            SealMountKind::File,
        )],
        MountAuthority::Project,
        &File::open(p.host.join("base")).unwrap(),
        &[],
    ))
    .unwrap()
}

/// The lane "Mixed folders and files": the placement is outside the host
/// roots. A writable folder under the roots and a writable placement file
/// pass the write reservation, the file by its placement label; a label for
/// the same file from inside the roots is refused.
#[test]
fn a_placement_file_reserves_by_its_own_label() {
    use crate::worker_vm::mount_claims::ReservationPins;
    let p = placed();
    let notes = grant(&p.roots.join("notes"), "/notes", SealMountKind::Directory);
    assert!(p.vms.admit_folders(&[&notes]).is_ok());
    let set = placement_files(&p);
    let reserve = |label: &Path| {
        p.vms.reserve_sealed_generation(
            "project",
            "mixed",
            ReservationPins::Eligible(&set),
            &[label.to_owned()],
            &[],
            None,
        )
    };
    let file = p.placement.join("b");
    drop(reserve(&file).unwrap());
    std::os::unix::fs::symlink(&file, p.roots.join("link")).unwrap();
    let refused = reserve(&p.roots.join("link")).err().unwrap();
    assert!(
        matches!(&refused, SandboxError::BuildDirRefused(m) if m == "noncanonical writable label"),
        "{refused}"
    );
}

/// R7 code 97, the lane "Mixed folders and files": the seal holds the
/// placement file `b` (/dev/shm), and the worker's build directory is in its
/// workspace under the roots, on another device. One regular file on another
/// device is disjoint (the host rule), in both orders: a placement run next
/// to a live build writer and a recorded build directory, then the run's own
/// build admission and another VM's build output next to the live run.
#[test]
fn a_placement_run_and_builds_in_the_roots_coexist() {
    use crate::worker_vm::mount_claims::{ReservationPins, fixture};
    let p = placed();
    let workspace = p.roots.join("sealed-canary");
    fixture::directory(workspace.join(".iii"));
    fixture::directory(workspace.join("build"));
    fixture::directory(p.roots.join("recorded"));
    // A build first: a directory recorded by a scoped token, and a writer.
    let scoped = crate::wire::scoped_auth_token("project", "builder");
    p.vms
        .claim_build_dir_for(
            &scoped,
            "builder",
            &p.roots.join("recorded"),
            "build_dir",
            None,
            None,
        )
        .unwrap();
    let out = p.roots.join("out");
    let (_, writer) = p
        .vms
        .claim_build_output("project", "writer", &out, out.to_str().unwrap(), &[])
        .unwrap();
    let set = placement_files(&p);
    let seal = p
        .vms
        .reserve_sealed_generation(
            "project",
            "mixed",
            ReservationPins::Eligible(&set),
            &[p.placement.join("b")],
            &[],
            None,
        )
        .unwrap();
    drop(writer);
    // The run's own build admission (the lane), and another VM's build.
    p.vms
        .claim_build_dir_for(
            "project",
            "mixed",
            &workspace.join("build"),
            "build_dir",
            None,
            Some(seal.marker()),
        )
        .unwrap();
    let other = p.roots.join("other");
    drop(
        p.vms
            .claim_build_output("project", "other", &other, other.to_str().unwrap(), &[])
            .unwrap(),
    );
    drop(seal);
}

/// A forked child keeps the manager's fds only until its exec. The
/// placement, its lock and every pinned grant are close-on-exec: the
/// placement file and its owner's copy, a host file, a folder, and the
/// reservation's pins.
#[test]
fn manager_fds_are_close_on_exec() {
    use crate::worker_vm::mount_claims::ReservationPins;
    use std::os::fd::{AsRawFd, RawFd};
    let cloexec = |fd: RawFd| {
        // SAFETY: F_GETFD reads the flags of a descriptor number.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        flags >= 0 && flags & libc::FD_CLOEXEC != 0
    };
    let p = placed();
    owner_only(&p.roots.join("h"));
    let set = placement_files(&p);
    let host = p
        .vms
        .admit_host_files(
            &[grant(&p.roots.join("h"), "/data/h", SealMountKind::File)],
            MountAuthority::Project,
        )
        .unwrap();
    let notes = grant(&p.roots.join("notes"), "/notes", SealMountKind::Directory);
    let (folders, _) = p.vms.admit_folders(&[&notes]).unwrap();
    let reservation = p
        .vms
        .reserve_sealed_generation(
            "project",
            "fds",
            ReservationPins::Eligible(&set),
            &[p.placement.join("b")],
            &[],
            None,
        )
        .unwrap();
    let copies = set
        .slots()
        .map(|(_, mode, fd)| (fd.try_clone().unwrap(), mode))
        .collect();
    let (owner, _channels) = crate::sealed::exact_file::Owner::new([1; 32], copies).unwrap();

    let placement = p.vms.project_placement.as_ref().unwrap();
    assert!(cloexec(placement.as_raw_fd()));
    for (_, _, fd) in set.slots().chain(host.slots()) {
        assert!(cloexec(fd.as_raw_fd()));
    }
    assert!(cloexec(folders[0].pin.as_raw_fd()));
    // Every descriptor of this process on the test's folders, the lock and
    // the copies included.
    let mut seen = 0;
    for entry in std::fs::read_dir("/proc/self/fd").unwrap().flatten() {
        let Ok(fd) = entry.file_name().to_string_lossy().parse::<RawFd>() else {
            continue;
        };
        let Ok(target) = std::fs::read_link(entry.path()) else {
            continue;
        };
        if target.starts_with(&p.placement) || target.starts_with(&p.host) {
            assert!(cloexec(fd), "fd {fd} on {} is inherited", target.display());
            seen += 1;
        }
    }
    assert!(seen >= 7, "{seen} descriptors");
    drop((owner, reservation, folders, host, set));
}

/// Rev 3.6: reserves a run of host files (path, read-only) and writable
/// folders, admitted as a start admits them.
fn run<'a>(
    p: &'a Placed,
    key: &str,
    files: &[(&Path, bool)],
    folders: &[&Path],
) -> Result<crate::worker_vm::mount_claims::SealedWriteReservation<'a>, SandboxError> {
    use crate::sealed::mounts::{PinnedMountSet, ProjectMountRoot};
    use crate::worker_vm::mount_claims::{ReservationPins, writable_root};
    let folders: Vec<_> = folders
        .iter()
        .enumerate()
        .map(|(i, f)| grant(f, &format!("/f{i}"), SealMountKind::Directory))
        .collect();
    let roots = if folders.is_empty() {
        vec![]
    } else {
        let (admitted, _) = p.vms.admit_folders(&folders.iter().collect::<Vec<_>>())?;
        admitted
            .iter()
            .map(|f| writable_root(&f.pin))
            .collect::<Result<Vec<_>, _>>()?
    };
    if files.is_empty() {
        let root = ProjectMountRoot::open(&p.roots).unwrap();
        let none = PinnedMountSet::admit(&root, &[], MountAuthority::Project, &[]).unwrap();
        let pins = ReservationPins::Direct(&none);
        return p
            .vms
            .reserve_sealed_generation("project", key, pins, &[], &roots, None);
    }
    let mounts: Vec<_> = files
        .iter()
        .enumerate()
        .map(|(i, (f, read_only))| SealMount {
            read_only: *read_only,
            ..grant(f, &format!("/data/h{i}"), SealMountKind::File)
        })
        .collect();
    let set = p.vms.admit_host_files(&mounts, MountAuthority::Project)?;
    let labels: Vec<_> = files.iter().map(|(f, _)| f.to_path_buf()).collect();
    p.vms.reserve_sealed_generation(
        "project",
        key,
        ReservationPins::Host(&set),
        &labels,
        &roots,
        None,
    )
}

/// Rev 3.6e: the umask 002 layout (files 0664, folders 0775), set on
/// purpose, is admitted: a writable host file and a writable folder
/// reserve. A folder above the file that others can write without the
/// sticky bit, or a file others can write, is refused; with the sticky bit
/// the folder passes.
#[test]
fn group_writable_grants_are_admitted() {
    use crate::worker_vm::mount_claims::fixture;
    use std::os::unix::fs::PermissionsExt;
    let p = placed();
    let notes = p.roots.join("notes");
    let shared = p.roots.join("shared");
    fixture::directory(&shared);
    let file = shared.join("h");
    owner_only(&file);
    let chmod = |path: &Path, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap()
    };
    for dir in [&p.roots, &notes, &shared] {
        chmod(dir, 0o775);
    }
    chmod(&file, 0o664);
    drop(run(&p, "a", &[(&file, false)], &[&notes]).unwrap());
    let refused = |e: SandboxError| {
        assert!(
            matches!(&e, SandboxError::BuildDirRefused(m) if m == "a writable scope or a \
                folder above it is owned by another user, is writable by others, or is a link \
                or special file"),
            "{e}"
        );
    };
    chmod(&shared, 0o777);
    refused(run(&p, "a", &[(&file, false)], &[]).err().unwrap());
    chmod(&shared, 0o1777);
    drop(run(&p, "a", &[(&file, false)], &[]).unwrap());
    chmod(&shared, 0o775);
    chmod(&file, 0o666);
    refused(run(&p, "a", &[(&file, false)], &[]).err().unwrap());
}

/// The one Rev 3.6 refusal: it names no path of either run.
fn live_overlap<T>(result: Result<T, SandboxError>, host: &Path) {
    let Err(error) = result else {
        panic!("a live overlap was admitted")
    };
    assert!(matches!(error, SandboxError::SourceRejected(_)), "{error}");
    let text = error.to_string();
    assert_eq!(
        text,
        "worker source rejected: a writable grant overlaps a live sealed run's writable grant"
    );
    assert!(!text.contains(host.to_str().unwrap()));
}

/// Rev 3.6, the first run wins: a writable exact file in a live run's
/// writable folder, and a writable folder that holds a live run's writable
/// exact file, are refused. Writable folders of two runs may overlap; a
/// read-only file may be in a live writable folder. The record ends with
/// its generation.
#[test]
fn live_runs_keep_writable_files_out_of_each_others_folders() {
    use crate::worker_vm::mount_claims::fixture;
    let p = placed();
    let notes = p.roots.join("notes");
    let deep = notes.join("deep");
    fixture::directory(&deep);
    fixture::directory(p.roots.join("apart"));
    let file = deep.join("h");
    owner_only(&file);
    // A folder first.
    let a = run(&p, "a", &[], &[&notes]).unwrap();
    live_overlap(run(&p, "b", &[(&file, false)], &[]), &p.host);
    drop(run(&p, "c", &[(&file, true)], &[]).unwrap());
    drop(run(&p, "d", &[], &[&deep]).unwrap());
    drop(a);
    // The record went with the generation: now the file is first.
    let b = run(&p, "b", &[(&file, false)], &[]).unwrap();
    live_overlap(run(&p, "a", &[], &[&notes]), &p.host);
    live_overlap(run(&p, "a", &[], &[&deep]), &p.host);
    drop(run(&p, "e", &[], &[&p.roots.join("apart")]).unwrap());
    drop(b);
    drop(run(&p, "a", &[], &[&notes]).unwrap());
}

/// Rev 3.6 for builds, in both orders: a build writes neither in nor above
/// a live run's writable folder, and a run's writable folder is neither in
/// nor above a live build's writable directory. The same refusal.
#[test]
fn builds_and_live_writable_folders_do_not_overlap() {
    use crate::worker_vm::mount_claims::fixture;
    let p = placed();
    let notes = p.roots.join("notes");
    let claim = |key: &str, out: &Path, mounts: &[WorkerMount]| {
        p.vms
            .claim_build_output("project", key, out, out.to_str().unwrap(), mounts)
            .map(|(_, writer)| writer)
    };
    let a = run(&p, "a", &[], &[&notes]).unwrap();
    live_overlap(claim("b", &notes.join("out"), &[]), &p.host);
    live_overlap(claim("b", &p.roots, &[]), &p.host);
    let into = [WorkerMount {
        host_path: notes.to_str().unwrap().into(),
        guest_path: "/notes".into(),
        read_only: false,
    }];
    live_overlap(claim("b", &p.roots.join("out"), &into), &p.host);
    drop(claim("b", &p.roots.join("apart"), &[]).unwrap());
    drop(a);
    // A live build first.
    let out = p.roots.join("built");
    let writer = claim("w", &out, &[]).unwrap();
    fixture::directory(out.join("sub"));
    live_overlap(run(&p, "a", &[], &[&out.join("sub")]), &p.host);
    live_overlap(run(&p, "a", &[], &[&p.roots]), &p.host);
    drop(run(&p, "a", &[], &[&notes]).unwrap());
    drop(writer);
    drop(run(&p, "a", &[], &[&out.join("sub")]).unwrap());
}

/// Rev 3.6 limits: a folder-only run never refuses on an unproved
/// footprint. It starts next to a live build whose footprint is unproved
/// (an untrusted parent); an exact-file seal there is still refused.
#[test]
fn a_folder_run_starts_next_to_an_unproved_build() {
    use crate::worker_vm::mount_claims::fixture;
    use std::os::unix::fs::PermissionsExt;
    let p = placed();
    let notes = p.roots.join("notes");
    let shared = p.roots.join("shared");
    fixture::directory(&shared);
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o777)).unwrap();
    let out = shared.join("out");
    let (_, writer) = p
        .vms
        .claim_build_output("project", "w", &out, out.to_str().unwrap(), &[])
        .unwrap();
    drop(run(&p, "a", &[], &[&notes]).unwrap());
    let file = notes.join("f");
    owner_only(&file);
    let refused = run(&p, "b", &[(&file, false)], &[]).err().unwrap();
    // R7 soak S1: it names the live build's record.
    assert!(
        matches!(&refused, SandboxError::BuildDirRefused(m)
            if m.starts_with("unproved writer footprint: ")
                && m.contains("`~/.iii/sandbox/workers/.active-build-writer-")),
        "{refused}"
    );
    drop(writer);
}

/// Rev 3.6 limits: a build next to a live folder-only run takes only the
/// containment check, no proof. With no file system on the allow list it
/// still runs; next to a live exact-file seal the proof refuses it.
#[test]
fn a_build_next_to_a_folder_run_takes_no_proof() {
    use crate::worker_vm::mount_claims::FOREIGN_FS;
    let p = placed();
    let claim = |key: &str, out: &Path| {
        p.vms
            .claim_build_output("project", key, out, out.to_str().unwrap(), &[])
            .map(|(_, writer)| writer)
    };
    let a = run(&p, "a", &[], &[&p.roots.join("notes")]).unwrap();
    FOREIGN_FS.set(true);
    drop(claim("b", &p.roots.join("out")).unwrap());
    FOREIGN_FS.set(false);
    drop(a);
    let file = p.roots.join("f");
    owner_only(&file);
    let seal = run(&p, "s", &[(&file, false)], &[]).unwrap();
    FOREIGN_FS.set(true);
    let refused = claim("c", &p.roots.join("out2")).err().unwrap();
    FOREIGN_FS.set(false);
    assert!(
        matches!(&refused, SandboxError::BuildDirRefused(m)
            if m == "writable overlap index requires a supported local filesystem"),
        "{refused}"
    );
    drop(seal);
}

/// Rev 3.6: a folder run whose writable folder holds, or is in, a recorded
/// build directory is refused, by the directory's chain.
#[test]
fn a_folder_run_is_refused_around_a_recorded_build_dir() {
    use crate::worker_vm::mount_claims::fixture;
    let p = placed();
    let recorded = p.roots.join("notes").join("built");
    fixture::directory(recorded.join("sub"));
    fixture::directory(p.roots.join("apart"));
    let scoped = crate::wire::scoped_auth_token("project", "builder");
    p.vms
        .claim_build_dir_for(&scoped, "builder", &recorded, "build_dir", None, None)
        .unwrap();
    live_overlap(run(&p, "a", &[], &[&p.roots.join("notes")]), &p.host);
    live_overlap(run(&p, "a", &[], &[&recorded.join("sub")]), &p.host);
    drop(run(&p, "a", &[], &[&p.roots.join("apart")]).unwrap());
}

/// Rev 3.6: a run's own build directory may be in its own writable folder,
/// at the start's build admission (`launch_owned`) and at a later start,
/// when the directory is recorded for its VM. Another VM's is refused, at
/// its `worker::start` too.
#[test]
fn a_run_builds_in_its_own_writable_folder() {
    use crate::worker_vm::mount_claims::fixture;
    let p = placed();
    let notes = p.roots.join("notes");
    let built = notes.join("built");
    fixture::directory(&built);
    let a = run(&p, "a", &[], &[&notes]).unwrap();
    p.vms
        .claim_build_dir_for("project", "a", &built, "build_dir", None, Some(a.marker()))
        .unwrap();
    // Another VM's `worker::start` build_dir in, at or above it.
    let other = crate::wire::scoped_auth_token("project", "c");
    for dir in [&built, &notes, &p.roots] {
        live_overlap(
            p.vms
                .claim_build_dir_for(&other, "c", dir, "build_dir", None, None),
            &p.host,
        );
    }
    drop(a);
    let scoped = crate::wire::scoped_auth_token("project", "a");
    p.vms
        .claim_build_dir_for(&scoped, "a", &built, "build_dir", None, None)
        .unwrap();
    drop(run(&p, "a", &[], &[&notes]).unwrap());
    live_overlap(run(&p, "b", &[], &[&notes]), &p.host);
}

/// Review probe: a run's own build_dir under its own writable folder.
#[test]
fn probe_own_build_dir_under_own_folder() {
    use crate::worker_vm::mount_claims::fixture;
    let p = placed();
    let notes = p.roots.join("notes");
    let built = notes.join("built");
    fixture::directory(&built);
    let a = run(&p, "a", &[], &[&notes]).unwrap();
    let r = p
        .vms
        .claim_build_dir_for("project", "a", &built, "build_dir", None, Some(a.marker()));
    drop(a);
    assert!(r.is_ok(), "{r:?}");
}

/// `f` returns before a FIFO at `fifo` gets a writer: it never opens the
/// FIFO for read. A helper gives it a writer after 2 s, so a blocked open
/// fails the test instead of hanging it.
fn without_fifo_open<T>(fifo: &Path, f: impl FnOnce() -> T) -> T {
    use std::os::unix::fs::OpenOptionsExt;
    let path = fifo.to_path_buf();
    let helper = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(2));
        for _ in 0..20 {
            let writer = std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&path);
            if writer.is_ok() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    });
    let started = std::time::Instant::now();
    let out = f();
    let took = started.elapsed();
    helper.join().unwrap();
    assert!(took < std::time::Duration::from_millis(1500), "{took:?}");
    out
}

/// Rev 3.6: the containment checks read a lineage with `O_PATH`: a FIFO at
/// a build's writable mount or at a recorded build directory never blocks
/// the check (it holds the claims lock and the base flock).
#[test]
fn a_fifo_never_blocks_the_containment_check() {
    use crate::worker_vm::mount_claims::fixture;
    let p = placed();
    let notes = p.roots.join("notes");
    let fifo = p.roots.join("fifo");
    nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::from_bits_truncate(0o600)).unwrap();
    let a = run(&p, "a", &[], &[&notes]).unwrap();
    let out = p.roots.join("out");
    let mounts = [WorkerMount {
        host_path: fifo.to_str().unwrap().into(),
        guest_path: "/fifo".into(),
        read_only: false,
    }];
    let _ = without_fifo_open(&fifo, || {
        p.vms
            .claim_build_output("project", "b", &out, out.to_str().unwrap(), &mounts)
            .map(|_| ())
    });
    drop(a);
    // A recorded build directory that the host replaced with a FIFO.
    let built = p.roots.join("built");
    fixture::directory(&built);
    let scoped = crate::wire::scoped_auth_token("project", "builder");
    p.vms
        .claim_build_dir_for(&scoped, "builder", &built, "build_dir", None, None)
        .unwrap();
    std::fs::remove_dir(&built).unwrap();
    nix::unistd::mkfifo(&built, nix::sys::stat::Mode::from_bits_truncate(0o600)).unwrap();
    drop(without_fifo_open(&built, || run(&p, "a", &[], &[&notes])).unwrap());
}

/// Rev 3.6: a writable folder whose root chain cannot be read (here the
/// `..` walk stops at a folder above it with no search permission) is
/// refused: S501 with no path.
#[test]
fn a_writable_folder_with_no_root_chain_is_refused() {
    use crate::worker_vm::mount_claims::writable_root;
    use std::os::unix::fs::PermissionsExt;
    let p = placed();
    let notes = grant(&p.roots.join("notes"), "/notes", SealMountKind::Directory);
    let (admitted, _) = p.vms.admit_folders(&[&notes]).unwrap();
    let mode = |m| std::fs::set_permissions(&p.roots, std::fs::Permissions::from_mode(m));
    mode(0o600).unwrap();
    let refused = writable_root(&admitted[0].pin).err();
    mode(0o700).unwrap();
    let refused = refused.unwrap();
    assert_eq!(
        refused.to_string(),
        "worker source rejected: a writable folder's identity chain cannot be read \
         (writable folder grants need Linux 5.8 or newer: statx STATX_MNT_ID)"
    );
    assert_eq!(refused.code().as_str(), "S501");
    assert!(writable_root(&admitted[0].pin).is_ok());
}

/// Review probe: a build into `.iii` below a live writable folder (the
/// folder view hides `.iii`).
#[test]
fn probe_build_into_hidden_iii() {
    use crate::worker_vm::mount_claims::fixture;
    let p = placed();
    let notes = p.roots.join("notes");
    fixture::directory(notes.join(".iii").join("build"));
    let a = run(&p, "a", &[], &[&notes]).unwrap();
    let out = notes.join(".iii").join("build").join("c");
    let r = p
        .vms
        .claim_build_output("project", "c", &out, out.to_str().unwrap(), &[])
        .map(|_| ());
    drop(a);
    assert!(r.is_ok(), "{r:?}");
}

/// Rev 3.6: Compose state under `.iii` (any case, also with trailing dots
/// or spaces, at any depth) below a live writable folder is no overlap, in
/// both orders, also for a recorded build directory: the folder proxy hides
/// it and never creates, renames or links a `.iii` name (`folder_proxy`
/// write tests). A build at or above the folder, or into it by a `..` past
/// `.iii`, is still refused.
#[test]
fn compose_state_under_iii_is_no_overlap() {
    use crate::worker_vm::mount_claims::fixture;
    let p = placed();
    let notes = p.roots.join("notes");
    let claim = |key: &str, out: &Path| {
        p.vms
            .claim_build_output("project", key, out, out.to_str().unwrap(), &[])
            .map(|(_, writer)| writer)
    };
    fixture::directory(notes.join("x").join(".III.").join("b"));
    let a = run(&p, "a", &[], &[&notes]).unwrap();
    // Existing, made below an existing `.iii`, and a `.iii` not made yet.
    drop(claim("b", &notes.join("x/.III./b")).unwrap());
    drop(claim("b", &notes.join("x/.III./b/new")).unwrap());
    drop(claim("b", &notes.join(".iii /build/c")).unwrap());
    live_overlap(claim("b", &notes.join("x/.iii2")), &p.host);
    live_overlap(claim("b", &notes.join(".iii/../y")), &p.host);
    live_overlap(claim("b", &notes), &p.host);
    // Next to a live exact-file seal, by the proof too.
    let file = p.roots.join("f");
    owner_only(&file);
    let seal = run(&p, "s", &[(&file, false)], &[]).unwrap();
    drop(claim("b", &notes.join("x/.III./b")).unwrap());
    live_overlap(claim("b", &notes.join("y")), &p.host);
    drop(seal);
    drop(a);
    // A live build in `.iii` first, then the folder run. (No exact file is
    // admitted under `.iii`.)
    let writer = claim("b", &notes.join("x/.III./b")).unwrap();
    drop(run(&p, "a", &[], &[&notes]).unwrap());
    drop(writer);
    // A recorded build directory in `.iii`.
    let scoped = crate::wire::scoped_auth_token("project", "builder");
    p.vms
        .claim_build_dir_for(
            &scoped,
            "builder",
            &notes.join("x/.III./b"),
            "build_dir",
            None,
            None,
        )
        .unwrap();
    drop(run(&p, "a", &[], &[&notes]).unwrap());
}

/// Rev 3.6: next to a live exact-file seal a build takes the proof, and the
/// containment check runs there too: a build into a live writable folder,
/// or with a writable mount of it, is refused. With only the folder run
/// live, a writable file mount in the folder is refused by its directory.
#[test]
fn a_build_into_a_live_folder_is_refused_next_to_a_seal() {
    let p = placed();
    let notes = p.roots.join("notes");
    let claim = |key: &str, out: &Path, mounts: &[WorkerMount]| {
        p.vms
            .claim_build_output("project", key, out, out.to_str().unwrap(), mounts)
            .map(|(_, writer)| writer)
    };
    let mount = |path: &Path| WorkerMount {
        host_path: path.to_str().unwrap().into(),
        guest_path: "/m".into(),
        read_only: false,
    };
    let a = run(&p, "a", &[], &[&notes]).unwrap();
    let file = p.roots.join("f");
    owner_only(&file);
    let seal = run(&p, "s", &[(&file, false)], &[]).unwrap();
    live_overlap(claim("b", &notes.join("out"), &[]), &p.host);
    live_overlap(claim("b", &p.roots.join("out"), &[mount(&notes)]), &p.host);
    drop(claim("b", &p.roots.join("out"), &[]).unwrap());
    drop(seal);
    let inside = notes.join("g");
    owner_only(&inside);
    live_overlap(
        claim("b", &p.roots.join("out2"), &[mount(&inside)]),
        &p.host,
    );
    drop(a);
    drop(claim("b", &p.roots.join("out2"), &[mount(&inside)]).unwrap());
}

/// What `f` logs with `tracing`, as text. A second dispatcher stays
/// registered: with one only, `tracing` computes a new callsite's interest
/// against the default of the thread that hits it first, and another
/// test's thread, with no subscriber, would cache `never` for it.
fn logged(f: impl FnOnce()) -> String {
    use std::sync::{Arc, Mutex, OnceLock};
    static OTHER: OnceLock<tracing::Dispatch> = OnceLock::new();
    OTHER.get_or_init(|| tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default()));
    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Sink {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let sink = Sink::default();
    let writer = sink.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, f);
    String::from_utf8(sink.0.lock().unwrap().clone()).unwrap()
}

/// `logged` sees an event whose callsite another thread, with no
/// subscriber, hit first while `logged` ran (the cause of a flake of
/// `a_live_overlap_logs_the_live_vm_on_the_host`).
#[test]
fn logged_sees_a_callsite_another_thread_hit_first() {
    fn hit() {
        tracing::warn!("logged probe");
    }
    let log = logged(|| {
        std::thread::spawn(hit).join().unwrap();
        hit();
    });
    assert_eq!(log.matches("logged probe").count(), 1, "{log}");
}

/// Rev 3.6: the refusal names no path; the host log has the live run's VM
/// id, for both orders and for a recorded build directory.
#[test]
fn a_live_overlap_logs_the_live_vm_on_the_host() {
    use crate::worker_vm::mount_claims::fixture;
    let p = placed();
    let notes = p.roots.join("notes");
    let a = run(&p, "a", &[], &[&notes]).unwrap();
    let out = notes.join("out");
    let log = logged(|| {
        live_overlap(
            p.vms
                .claim_build_output("project", "b", &out, out.to_str().unwrap(), &[]),
            &p.host,
        )
    });
    assert!(
        log.contains(&format!("live_vm={}", crate::worker_vm::vm_id("a"))),
        "{log}"
    );
    drop(a);
    let file = notes.join("f");
    owner_only(&file);
    let s = run(&p, "s", &[(&file, false)], &[]).unwrap();
    let log = logged(|| live_overlap(run(&p, "a", &[], &[&notes]), &p.host));
    assert!(
        log.contains(&format!("live_vm={}", crate::worker_vm::vm_id("s"))),
        "{log}"
    );
    drop(s);
    let built = notes.join("built");
    fixture::directory(&built);
    let scoped = crate::wire::scoped_auth_token("project", "builder");
    p.vms
        .claim_build_dir_for(&scoped, "builder", &built, "build_dir", None, None)
        .unwrap();
    let log = logged(|| live_overlap(run(&p, "a", &[], &[&notes]), &p.host));
    assert!(
        log.contains(&format!("live_vm={}", crate::worker_vm::vm_id("builder"))),
        "{log}"
    );
    assert!(!log.contains(p.host.to_str().unwrap()), "{log}");
}

/// A label with `//` or `/./` parts is the same label: the reservation
/// proves its plain form.
#[test]
fn a_label_with_empty_parts_reserves_by_its_plain_form() {
    let p = placed();
    let file = p.roots.join("notes").join("h");
    owner_only(&file);
    let spelled = PathBuf::from(format!("{}//notes/./h", p.roots.display()));
    drop(run(&p, "a", &[(&spelled, false)], &[]).unwrap());
}
