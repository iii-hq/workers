// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
use nix::fcntl::{FcntlArg, fcntl};
use std::fs;
use std::os::unix::fs::FileExt;

struct Project {
    _temp: tempfile::TempDir,
    root: ProjectMountRoot,
}

impl Project {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        // macOS's tempdir may itself have a symlink above it. The configured root
        // in this fixture is the physical directory, not the symlinked spelling.
        let path = temp.path().canonicalize().unwrap();
        fs::create_dir(path.join("data")).unwrap();
        fs::write(path.join("data/item"), b"original").unwrap();
        Self {
            root: ProjectMountRoot::open(&path).unwrap(),
            _temp: temp,
        }
    }

    fn mount(&self, rel: &str, guest: &str, kind: SealMountKind, read_only: bool) -> SealMount {
        SealMount {
            host_path: self.root.label.join(rel).to_str().unwrap().into(),
            guest_path: guest.into(),
            kind,
            read_only,
        }
    }

    fn admit(&self, mounts: &[SealMount]) -> Result<PinnedMountSet> {
        PinnedMountSet::admit(&self.root, mounts, MountAuthority::Project, &[])
    }
}
#[test]
fn admission_invariant_source_root_selection() {
    let p = Project::new();
    let q = Project::new();
    let source = p.root.label.join("data");
    let roots = [q.root.label.clone(), p.root.label.clone()];
    let root = ProjectMountRoot::for_source(&roots, &source, false).unwrap();
    let pinned = root.pin_source(&source, &q.root.dir).unwrap();
    assert_eq!(
        identity(pinned.dir()).unwrap(),
        identity(&File::open(&source).unwrap()).unwrap()
    );
    assert!(ProjectMountRoot::for_source(&roots, &source, true).is_err());
    let nested = [p.root.label.clone(), source.clone()];
    assert!(ProjectMountRoot::for_source(&nested, &source, false).is_err());
}

#[test]
fn admission_invariant_exact_files_have_one_link() {
    let p = Project::new();
    fs::hard_link(p.root.label.join("data/item"), p.root.label.join("alias")).unwrap();
    for ro in [true, false] {
        assert!(matches!(
            p.admit(&[p.mount("alias", "/item", SealMountKind::File, ro)]),
            Err(MountError::Reserved)
        ));
    }
}

#[test]
fn admission_invariant_manager_below_source_is_unsupported_even_under_excluded_name() {
    let p = Project::new();
    let manager = p.root.label.join(".iii/manager");
    fs::create_dir_all(&manager).unwrap();
    let manager = File::open(manager).unwrap();
    let root =
        ProjectMountRoot::for_source(std::slice::from_ref(&p.root.label), &p.root.label, false)
            .unwrap();
    assert!(matches!(
        root.pin_source(&p.root.label, &manager),
        Err(MountError::Reserved)
    ));
    assert!(
        root.pin_source(&p.root.label.join("data"), &manager)
            .is_ok()
    );
}

#[test]
fn files_are_the_exact_leaf_with_the_authorized_open_mode() {
    let p = Project::new();
    let host = p.root.label.join("data/item");
    for (read_only, mode, flags) in [
        (true, GrantMode::ReadOnly, libc::O_RDONLY),
        (false, GrantMode::ReadWrite, libc::O_RDWR),
    ] {
        let set = p
            .admit(&[p.mount("data/item", "/config/item", SealMountKind::File, read_only)])
            .unwrap();
        let [pin] = set.mounts() else {
            panic!("expected one mount")
        };
        assert_eq!(
            (pin.kind, pin.mode, pin.guest_path.as_str()),
            (SealMountKind::File, mode, "/config/item")
        );
        let m = fs::metadata(&host).unwrap();
        assert_eq!(pin.identity, (m.dev(), m.ino()));
        let dup = File::from(pin.as_fd().try_clone_to_owned().unwrap());
        assert!(dup.metadata().unwrap().is_file());
        assert_eq!(
            fcntl(&dup, FcntlArg::F_GETFL).unwrap() & libc::O_ACCMODE,
            flags
        );
        assert_ne!(fcntl(pin, FcntlArg::F_GETFD).unwrap() & libc::FD_CLOEXEC, 0);
        if read_only {
            assert!(dup.write_at(b"new", 0).is_err());
        } else {
            dup.write_all_at(b"updated!", 0).unwrap();
            assert_eq!(fs::read(&host).unwrap(), b"updated!");
        }
    }
}

#[test]
fn directory_access_is_a_backend_policy_not_an_rdwr_directory_fd() {
    let p = Project::new();
    for (ro, mode) in [(true, GrantMode::ReadOnly), (false, GrantMode::ReadWrite)] {
        let set = p
            .admit(&[p.mount("data", "/data", SealMountKind::Directory, ro)])
            .unwrap();
        let pin = &set.mounts()[0];
        assert_eq!((pin.kind, pin.mode), (SealMountKind::Directory, mode));
        assert_eq!(
            fcntl(pin, FcntlArg::F_GETFL).unwrap() & libc::O_ACCMODE,
            libc::O_RDONLY
        );
        let child = File::from(openat(pin, "item", OFlag::O_RDONLY, Mode::empty()).unwrap());
        assert_eq!(
            identity(&child).unwrap(),
            identity(&File::open(p.root.label.join("data/item")).unwrap()).unwrap()
        );
    }
}

#[test]
fn exact_kind_and_component_overlap_are_checked_before_handoff() {
    let p = Project::new();
    for (path, wrong) in [
        ("data", SealMountKind::File),
        ("data/item", SealMountKind::Directory),
    ] {
        assert_eq!(
            p.admit(&[p.mount(path, "/grant", wrong, true)]).err(),
            Some(MountError::WrongKind)
        );
    }
    for dir_spelling in ["data/item/", "data/item/."] {
        assert_eq!(
            p.admit(&[p.mount(dir_spelling, "/item", SealMountKind::File, true)])
                .err(),
            Some(MountError::WrongKind)
        );
    }
    for guest in ["/data", "/data/nested"] {
        assert_eq!(
            p.admit(&[
                p.mount("data/item", guest, SealMountKind::File, true),
                p.mount("data", "/data", SealMountKind::Directory, false)
            ])
            .err(),
            Some(MountError::Invalid)
        );
    }
    assert!(p.admit(&[]).unwrap().mounts().is_empty());
}

#[test]
fn protected_paths_and_scoped_writes_are_not_grants() {
    let p = Project::new();
    let ns = p.root.label.join(".iii/compose/test");
    fs::create_dir_all(&ns).unwrap();
    fs::write(ns.join("example.json"), b"{}").unwrap();
    let set = p
        .admit(&[p.mount("data", "/data", SealMountKind::Directory, true)])
        .unwrap();
    let ids: HashSet<_> = set.hidden_directories().collect();
    for d in [".iii", ".iii/compose", ".iii/compose/test"] {
        assert!(ids.contains(&identity(&File::open(p.root.label.join(d)).unwrap()).unwrap()));
    }
    for name in [".iii/compose/test/example.json", ".III/item"] {
        assert_eq!(
            p.admit(&[p.mount(name, "/config/item", SealMountKind::File, true)])
                .err(),
            Some(MountError::Reserved)
        );
    }
    for guest in ["/workspace/data", "/mnt", "/opt/iii/sub", "/data;a"] {
        assert_eq!(
            p.admit(&[p.mount("data", guest, SealMountKind::Directory, true)])
                .err(),
            Some(MountError::Invalid)
        );
    }
    let write = p.mount("data/item", "/config/item", SealMountKind::File, false);
    assert_eq!(
        PinnedMountSet::admit(&p.root, &[write], MountAuthority::Scoped, &[]).err(),
        Some(MountError::Scope)
    );
    let read = p.mount("data/item", "/config/item", SealMountKind::File, true);
    assert!(PinnedMountSet::admit(&p.root, &[read], MountAuthority::Scoped, &[]).is_ok());
    let state = p.root.label.join("data/adapter-state");
    fs::create_dir(&state).unwrap();
    assert_eq!(
        PinnedMountSet::admit(
            &p.root,
            &[p.mount("data", "/data", SealMountKind::Directory, true)],
            MountAuthority::Project,
            &[File::open(state).unwrap()]
        )
        .err(),
        Some(MountError::Reserved)
    );
}

#[test]
fn an_anchor_inside_a_reserved_tree_is_not_an_independent_project() {
    let p = Project::new();
    let anchor = ProjectMountRoot::open(&p.root.label.join("data")).unwrap();
    let m = p.mount("data/item", "/config/item", SealMountKind::File, true);
    assert_eq!(
        PinnedMountSet::admit(
            &anchor,
            &[m],
            MountAuthority::Project,
            &[p.root.dir.try_clone().unwrap()]
        )
        .err(),
        Some(MountError::Reserved)
    );
}

#[test]
fn no_ambient_root_and_no_full_project_export() {
    let p = Project::new();
    let q = Project::new();
    assert_eq!(
        ProjectMountRoot::open(Path::new("/")).err(),
        Some(MountError::OutsideRoot)
    );
    assert_eq!(
        p.admit(&[q.mount("data/item", "/config/item", SealMountKind::File, true)])
            .err(),
        Some(MountError::OutsideRoot)
    );
    assert_eq!(
        p.admit(&[p.mount("", "/project", SealMountKind::Directory, true)])
            .err(),
        Some(MountError::OutsideRoot)
    );
}

#[test]
fn renaming_and_replacing_names_does_not_retarget_either_fd() {
    let p = Project::new();
    let set = p
        .admit(&[
            p.mount("data", "/folder", SealMountKind::Directory, true),
            p.mount("data/item", "/config/item", SealMountKind::File, false),
        ])
        .unwrap();
    let data = p.root.label.join("data");
    let moved = p.root.label.join("moved");
    fs::rename(&data, &moved).unwrap();
    fs::create_dir(&data).unwrap();
    fs::write(data.join("item"), b"replacement").unwrap();
    fs::rename(moved.join("item"), moved.join("renamed")).unwrap();
    let file = File::from(set.mounts()[1].as_fd().try_clone_to_owned().unwrap());
    file.write_all_at(b"updated!", 0).unwrap();
    let child =
        File::from(openat(&set.mounts()[0], "renamed", OFlag::O_RDONLY, Mode::empty()).unwrap());
    assert_eq!(identity(&child).unwrap(), set.mounts()[1].identity);
    assert_eq!(fs::read(moved.join("renamed")).unwrap(), b"updated!");
    assert_eq!(fs::read(data.join("item")).unwrap(), b"replacement");
}

#[cfg(target_os = "linux")]
#[test]
fn a_late_failure_drops_all_earlier_object_and_state_pins() {
    let p = Project::new();
    fs::create_dir_all(p.root.label.join(".iii/compose/test")).unwrap();
    // Count only this fixture's fds, not unrelated tests' process-wide fd usage.
    let count = || {
        fs::read_dir("/proc/self/fd")
            .unwrap()
            .flatten()
            .filter_map(|entry| fs::read_link(entry.path()).ok())
            .filter(|path| path.starts_with(&p.root.label))
            .count()
    };
    let mounts = [
        p.mount("data", "/data", SealMountKind::Directory, true),
        p.mount("data/item", "/item", SealMountKind::File, false),
        p.mount("missing", "/more", SealMountKind::File, true),
    ];
    let before = count();
    let set = p.admit(&mounts[..2]).unwrap();
    assert_eq!(count(), before + 5); // two grants and three state directories
    drop(set);
    assert_eq!(count(), before);
    assert_eq!(p.admit(&mounts).err(), Some(MountError::Unavailable));
    assert_eq!(count(), before);
}

#[test]
fn boot_lane_refuses_entire_mixed_batch_without_a_policy_lease() {
    let p = Project::new();
    let mounts = [
        p.mount("data/item", "/item", SealMountKind::File, true),
        p.mount("data", "/notes", SealMountKind::Directory, true),
    ];
    let err = BootFileGrants::check(&mounts, MountAuthority::Project).err();
    assert_eq!(err, Some(MountError::DirectoryAuthorityUnavailable));
    // A caller cannot bypass the gate by relabeling a directory as a file:
    // the final pin rechecks the actual object before it can reach handoff.
    let mislabeled = [p.mount("data", "/notes", SealMountKind::File, true)];
    let grants = BootFileGrants::check(&mislabeled, MountAuthority::Scoped).unwrap();
    assert_eq!(grants.pin(&p.root, &[]).err(), Some(MountError::WrongKind));
}

#[test]
fn anchored_open_accepts_the_file_but_never_a_link_in_its_path() {
    use std::os::unix::fs::symlink;
    let p = Project::new();
    symlink("data", p.root.label.join("via-dir")).unwrap();
    symlink("item", p.root.label.join("data/via-file")).unwrap();
    let open = |rel: &str| open_relative(&p.root.dir, Path::new(rel), OFlag::O_RDONLY, true);
    assert!(open("data/item").unwrap().metadata().unwrap().is_file());
    for rel in ["via-dir/item", "data/via-file"] {
        assert_eq!(open(rel).unwrap_err(), Errno::ELOOP);
    }
}
