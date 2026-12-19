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
    let root = ProjectMountRoot::for_source(&roots, &source, false, None).unwrap();
    let pinned = root.pin_source(&source, &q.root.dir).unwrap();
    assert_eq!(
        identity(pinned.dir()).unwrap(),
        identity(&File::open(&source).unwrap()).unwrap()
    );
    assert!(ProjectMountRoot::for_source(&roots, &source, true, None).is_err());
    let nested = [p.root.label.clone(), source.clone()];
    assert!(ProjectMountRoot::for_source(&nested, &source, false, None).is_err());
}

/// `III_SANDBOX_PROJECT_ROOT`: Compose sends two or more roots; the project
/// root is the mount authority, and the source may be in another root.
#[test]
fn the_project_root_is_the_mount_authority_among_many_roots() {
    let project = Project::new();
    let packages = Project::new();
    let other = Project::new();
    let roots = [project.root.label.clone(), packages.root.label.clone()];
    let source = packages.root.label.join("data");
    let project_root = Some(project.root.label.as_path());
    let selected = ProjectMountRoot::for_source(&roots, &source, true, project_root).unwrap();
    let id = |r: &ProjectMountRoot| identity(&r.dir).unwrap();
    assert_eq!(id(selected.mount_root()), id(&project.root));
    assert_eq!(id(selected.selected()), id(&packages.root));
    selected.pin_source(&source, &other.root.dir).unwrap();
    // A mount in the package root is outside the mount authority.
    let in_packages = packages.mount("data/item", "/item", SealMountKind::File, true);
    assert_eq!(
        PinnedMountSet::admit(
            selected.mount_root(),
            &[in_packages],
            MountAuthority::Project,
            &[]
        )
        .err(),
        Some(MountError::OutsideRoot)
    );
    // Not a host root, by identity: refused for every run with mounts.
    let not_root = Some(other.root.label.as_path());
    let refused = ProjectMountRoot::for_source(&roots, &source, true, not_root).err();
    assert_eq!(refused, Some(MountError::ProjectRootNotHostRoot));
    assert_eq!(
        refused.unwrap().to_string(),
        "III_SANDBOX_PROJECT_ROOT is not a host root"
    );
    let missing = other.root.label.join("absent");
    assert_eq!(
        ProjectMountRoot::for_source(&roots, &source, true, Some(&missing)).err(),
        Some(MountError::ProjectRootNotHostRoot)
    );
    // Also without mounts: the variable is set by Compose, never wrong.
    assert_eq!(
        ProjectMountRoot::for_source(&roots, &source, false, not_root).err(),
        Some(MountError::ProjectRootNotHostRoot)
    );
    let selected = ProjectMountRoot::for_source(&roots, &source, false, project_root).unwrap();
    assert_eq!(id(selected.selected()), id(&packages.root));
    // Unset: a run with mounts needs exactly one root, as before.
    assert_eq!(
        ProjectMountRoot::for_source(&roots, &source, true, None).err(),
        Some(MountError::OutsideRoot)
    );
}

/// With `III_SANDBOX_PROJECT_ROOT` only: Compose's roots are the project,
/// the package cache (often missing) and each VM worker's folder (often
/// inside the project).
#[test]
fn compose_roots_a_missing_root_is_skipped_and_a_nested_one_merged() {
    let project = Project::new();
    let label = &project.root.label;
    let worker = label.join("data");
    let gone = tempfile::tempdir().unwrap();
    let missing = gone.path().canonicalize().unwrap().join("no-such-packages");
    let id = |r: &ProjectMountRoot| identity(&r.dir).unwrap();
    for roots in [
        vec![label.clone(), missing.clone(), worker.clone()],
        vec![worker.clone(), missing.clone(), label.clone()],
    ] {
        // With and without mounts: Compose sends these roots for both.
        for has_mounts in [true, false] {
            let selected =
                ProjectMountRoot::for_source(&roots, &worker, has_mounts, Some(label)).unwrap();
            assert_eq!(id(selected.mount_root()), id(&project.root));
            assert_eq!(id(selected.selected()), id(&project.root));
            selected
                .pin_source(&worker, &Project::new().root.dir)
                .unwrap();
        }
    }
    // Unset: both stay errors, as before.
    let nested = [label.clone(), worker.clone()];
    assert_eq!(
        ProjectMountRoot::for_source(&nested, &worker, false, None).err(),
        Some(MountError::Reserved)
    );
    let absent = [label.clone(), missing];
    assert_eq!(
        ProjectMountRoot::for_source(&absent, &worker, false, None).err(),
        Some(MountError::Unavailable)
    );
}

/// A merged worker root keeps its own state reserved: a `.iii` that is a
/// symlink to another name refuses, as it does for the project root.
#[test]
fn compose_roots_a_merged_root_keeps_its_state_reserved() {
    let project = Project::new();
    let label = &project.root.label;
    let worker = label.join("worker");
    fs::create_dir_all(worker.join(".iii/compose/ns")).unwrap();
    let roots = [label.clone(), worker.clone()];
    let source = label.join("data");
    let selected = ProjectMountRoot::for_source(&roots, &source, true, Some(label)).unwrap();
    let id = |path: &Path| identity(&File::open(path).unwrap()).unwrap();
    let merged: Vec<_> = selected
        .merged_state()
        .unwrap()
        .iter()
        .map(|f| identity(f).unwrap())
        .collect();
    for state in [".iii", ".iii/compose", ".iii/compose/ns"] {
        assert!(merged.contains(&id(&worker.join(state))), "{state}");
    }
    let manager = Project::new();
    selected.pin_source(&source, &manager.root.dir).unwrap();
    // `.iii` a symlink to `real`: `real` would be the state under another name.
    fs::rename(worker.join(".iii"), worker.join("real")).unwrap();
    std::os::unix::fs::symlink("real", worker.join(".iii")).unwrap();
    let selected = ProjectMountRoot::for_source(&roots, &source, true, Some(label)).unwrap();
    assert_eq!(
        selected.merged_state().err(),
        Some(MountError::StateUnavailable)
    );
    assert!(selected.pin_source(&source, &manager.root.dir).is_err());
}

/// A host root with a `.iii` part (Compose's package cache in `~/.iii`)
/// holds no sealed source or mount: skipped when the project root is set.
#[test]
fn compose_roots_a_root_in_iii_state_is_skipped() {
    let project = Project::new();
    let label = &project.root.label;
    let home = tempfile::tempdir().unwrap();
    let packages = home
        .path()
        .canonicalize()
        .unwrap()
        .join(".iii/compose/packages");
    fs::create_dir_all(&packages).unwrap();
    let roots = [label.clone(), packages];
    let source = label.join("data");
    assert!(ProjectMountRoot::for_source(&roots, &source, true, Some(label)).is_ok());
    assert!(ProjectMountRoot::for_source(&roots, &source, false, Some(label)).is_ok());
    // Unset: refused, as before.
    assert_eq!(
        ProjectMountRoot::for_source(&roots, &source, false, None).err(),
        Some(MountError::OutsideRoot)
    );
}

#[test]
fn compose_roots_a_root_nested_in_another_root_still_fails_closed() {
    let project = Project::new();
    let other = Project::new();
    let label = &project.root.label;
    let source = label.join("data");
    let roots = [
        label.clone(),
        other.root.label.clone(),
        other.root.label.join("data"),
    ];
    assert_eq!(
        ProjectMountRoot::for_source(&roots, &source, true, Some(label)).err(),
        Some(MountError::Reserved)
    );
}

#[test]
fn compose_roots_only_not_found_is_skipped() {
    use std::os::unix::fs::PermissionsExt;
    let project = Project::new();
    let label = &project.root.label;
    let source = label.join("data");
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let file = base.join("file");
    fs::write(&file, b"x").unwrap();
    let dangling = base.join("dangling");
    std::os::unix::fs::symlink(base.join("absent"), &dangling).unwrap();
    let mut bad = vec![file, dangling, base.join("file/below")];
    let locked = base.join("locked");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads through a mode-0 folder; the case needs another user.
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } != 0 {
        bad.push(locked.join("packages"));
    }
    for root in bad {
        let roots = [label.clone(), root.clone()];
        let refused = ProjectMountRoot::for_source(&roots, &source, true, Some(label));
        assert_eq!(
            refused.err(),
            Some(MountError::Unavailable),
            "{}",
            root.display()
        );
    }
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
}

/// B3: a sealed Compose package (`.iii/workers/<n>`) takes grants. Each
/// grant reserves the package folder and `.iii/workers` by identity.
#[test]
fn a_package_source_takes_grants_that_reserve_the_package() {
    let p = Project::new();
    let label = &p.root.label;
    let workers = label.join(".iii/workers");
    let pkg = workers.join("pkg");
    fs::create_dir_all(&pkg).unwrap();
    let manager = Project::new();
    let roots = [label.clone()];
    let source = ProjectMountRoot::for_source(&roots, &pkg, true, Some(label))
        .unwrap()
        .pin_source(&pkg, &manager.root.dir)
        .unwrap();
    let package = source.package_state().unwrap();
    let ids: Vec<_> = package.iter().map(|f| identity(f).unwrap()).collect();
    let id = |path: &Path| identity(&File::open(path).unwrap()).unwrap();
    assert_eq!(ids, [id(&workers), id(&pkg)]);
    let item = p.mount("data/item", "/item", SealMountKind::File, true);
    let set = PinnedMountSet::admit(&p.root, &[item], MountAuthority::Project, &package).unwrap();
    let hidden: Vec<_> = set.hidden_directories().collect();
    assert!(hidden.contains(&id(&workers)) && hidden.contains(&id(&pkg)));
    fs::write(pkg.join("file"), b"x").unwrap();
    let in_package = p.mount(".iii/workers/pkg/file", "/p", SealMountKind::File, true);
    assert!(
        PinnedMountSet::admit(&p.root, &[in_package], MountAuthority::Project, &package).is_err()
    );
    // Any other source reserves nothing more.
    let plain = ProjectMountRoot::for_source(&roots, &label.join("data"), true, Some(label))
        .unwrap()
        .pin_source(&label.join("data"), &manager.root.dir)
        .unwrap();
    assert!(plain.package_state().unwrap().is_empty());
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
    let root = ProjectMountRoot::for_source(
        std::slice::from_ref(&p.root.label),
        &p.root.label,
        false,
        None,
    )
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

/// F18: the S305 `fix_note` of an unstable file system names every one this
/// list refuses, so a new entry cannot leave the note stale.
#[cfg(target_os = "linux")]
#[test]
fn the_unstable_file_system_note_names_every_refused_one() {
    let payload =
        crate::sandbox_daemon::SandboxError::UnsupportedFilesystem(String::new()).to_payload();
    let note = payload["fix_note"].as_str().unwrap().to_ascii_lowercase();
    for (_, name) in UNSTABLE {
        assert!(note.contains(name), "{name}: {note}");
    }
}

/// macOS (P17): an exact file whose ACL, or its folder's up to the project
/// root, lets another user write it is not a grant; deny entries pass.
#[cfg(target_os = "macos")]
#[test]
fn an_acl_for_others_on_a_file_or_its_folders_refuses_the_grant() {
    let acl = |args: &[&str], path: &Path| {
        let out = std::process::Command::new("/bin/chmod")
            .args(args)
            .arg(path)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    let p = Project::new();
    let admit = || p.admit(&[p.mount("data/item", "/item", SealMountKind::File, false)]);
    admit().unwrap();
    for path in [
        p.root.label.join("data/item"),
        p.root.label.join("data"),
        p.root.label.clone(),
    ] {
        acl(&["+a", "everyone deny delete"], &path);
        admit().unwrap();
        acl(&["+a", "everyone allow write"], &path);
        assert!(
            matches!(admit(), Err(MountError::SharedAcl)),
            "{path:?}"
        );
        acl(&["-N"], &path);
    }
    admit().unwrap();
}
