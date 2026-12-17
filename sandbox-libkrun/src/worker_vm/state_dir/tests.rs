// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;

#[cfg(target_os = "linux")]
fn mode(path: &Path) -> u32 {
    std::fs::symlink_metadata(path).unwrap().mode() & 0o7777
}

#[cfg(target_os = "linux")]
fn chmod(path: &Path, mode: u32) {
    std::fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
}

/// A private temporary home, under no lax folder of the runner.
#[cfg(target_os = "linux")]
fn home() -> (tempfile::TempDir, PathBuf) {
    let t = crate::worker_vm::mount_claims::fixture::area();
    let home = t.path().canonicalize().unwrap();
    (t, home)
}

#[cfg(target_os = "linux")]
fn layout(home: &Path) -> (PathBuf, PathBuf) {
    let root = home.join(".iii/sandbox");
    (root.clone(), root.join("workers"))
}

#[cfg(target_os = "linux")]
fn message(e: SandboxError) -> String {
    match e {
        SandboxError::StateFolderRefused(m) => m,
        e => panic!("not a state folder refusal: {e}"),
    }
}

/// Folders above the adapter's own, by owner and mode alone.
#[test]
fn a_host_folder_may_be_group_writable_but_not_foreign_or_open_to_others() {
    let me = 1000;
    for (uid, mode) in [
        (me, 0o755),
        (me, 0o775),
        (0, 0o775),
        (0, 0o1777),
        (me, 0o1777),
    ] {
        assert_eq!(host_fault(uid, mode, me), None, "{uid} {mode:o}");
    }
    let foreign = host_fault(1001, 0o755, me).unwrap();
    assert_eq!(
        foreign,
        "is owned by another user (uid 1001); make uid 1000 or root its owner"
    );
    for (uid, mode) in [(me, 0o777), (0, 0o757)] {
        assert_eq!(
            host_fault(uid, mode, me).unwrap(),
            "is writable by others without the sticky bit; check its contents, then chmod o-w"
        );
    }
}

/// A group-writable `~/.iii` passes; the adapter's own folders that were
/// 0775 or 0770 end 0700, and a missing one is made 0700.
#[cfg(target_os = "linux")]
#[test]
fn lax_own_folders_are_set_private_and_a_group_writable_home_iii_passes() {
    let (_t, home) = home();
    let (root, base) = layout(&home);
    private_dirs(&root).unwrap();
    for dir in [home.join(".iii"), root.clone()] {
        chmod(&dir, 0o775);
    }
    ensure(&root, &base).unwrap();
    assert_eq!(mode(&home.join(".iii")), 0o775);
    assert_eq!(mode(&root), 0o700);
    assert_eq!(mode(&base), 0o700);
    chmod(&base, 0o770);
    ensure(&root, &base).unwrap();
    assert_eq!(mode(&base), 0o700);
}

/// Review M2: an own folder that others can write is refused, never
/// changed: what they planted in it would stay.
#[cfg(target_os = "linux")]
#[test]
fn an_own_folder_others_can_write_is_refused() {
    let (_t, home) = home();
    let (root, base) = layout(&home);
    private_dirs(&base).unwrap();
    for dir in [&root, &base] {
        chmod(dir, 0o777);
        let refused = message(ensure(&root, &base).unwrap_err());
        let name = if dir == &base {
            "adapter state folder `~/.iii/sandbox/workers`"
        } else {
            "adapter folder `~/.iii/sandbox`"
        };
        let uid = unsafe { libc::geteuid() };
        assert_eq!(
            refused,
            format!("{name} is writable by others (uid {uid}); check its contents, then chmod o-w")
        );
        assert_eq!(mode(dir), 0o777);
        chmod(dir, 0o700);
    }
}

/// A folder above the adapter's own that others can write without the
/// sticky bit refuses the state, with what to run; sticky, it passes.
#[cfg(target_os = "linux")]
#[test]
fn an_open_host_folder_refuses_the_state_folder() {
    let (_t, home) = home();
    let (root, base) = layout(&home);
    chmod(&home, 0o777);
    let refused = message(ensure(&root, &base).unwrap_err());
    assert_eq!(
        refused,
        "a folder above `~/.iii` is writable by others without the sticky bit; check its \
         contents, then chmod o-w"
    );
    chmod(&home.join(".iii"), 0o777);
    chmod(&home, 0o700);
    let refused = message(ensure(&root, &base).unwrap_err());
    assert!(
        refused.starts_with("`~/.iii` is writable by others"),
        "{refused}"
    );
    chmod(&home.join(".iii"), 0o775);
    chmod(&home, 0o777);
    chmod(&home, 0o1777);
    ensure(&root, &base).unwrap();
    chmod(&home, 0o700);
}

/// An own folder held by another user (here root) or a link is refused,
/// and never changed.
#[cfg(target_os = "linux")]
#[test]
fn a_foreign_or_linked_own_folder_is_refused() {
    // Under euid 0 the host's /dev/shm would be this user's: not a fixture.
    if unsafe { libc::geteuid() } != 0 {
        let shm = Path::new("/dev/shm");
        let before = mode(shm);
        let refused = message(ensure(shm, shm).unwrap_err());
        assert!(
            refused.starts_with(
                "adapter state folder is owned by another user (uid 0); remove it, or make uid "
            ),
            "{refused}"
        );
        assert_eq!(mode(shm), before);
    }
    let (_t, home) = home();
    let (root, base) = layout(&home);
    private_dirs(&home.join("real")).unwrap();
    private_dirs(&home.join(".iii")).unwrap();
    std::os::unix::fs::symlink(home.join("real"), &root).unwrap();
    let refused = message(ensure(&root, &base).unwrap_err());
    // Review L4: nothing is made through the link before the walk.
    assert!(!home.join("real/workers").exists());
    assert!(
        refused.starts_with(
            "adapter folder `~/.iii/sandbox` is not a directory, is a link, or cannot be opened"
        ),
        "{refused}"
    );
    assert!(!refused.contains(home.to_str().unwrap()), "{refused}");
}

/// The S-code: a host fault (S300), never S501 against the grants.
#[test]
fn a_state_folder_refusal_is_s300() {
    let e = SandboxError::StateFolderRefused("x".into());
    assert_eq!(e.code().as_str(), "S300");
    assert_eq!(e.to_string(), "adapter state folder refused: x");
}

/// Review L4: the proven folder, opened again, takes a lock of its own; a
/// copy of the descriptor would share the first lock and exclude nothing.
#[cfg(target_os = "linux")]
#[test]
fn a_reopened_state_folder_locks_on_its_own() {
    let (_t, home) = home();
    let (root, base) = layout(&home);
    let dir = ensure(&root, &base).unwrap();
    dir.lock().unwrap();
    assert!(dir.try_clone().unwrap().try_lock().is_ok());
    assert!(matches!(
        reopen(&dir).unwrap().try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    let m = dir.metadata().unwrap();
    let again = std::fs::metadata(&base).unwrap();
    assert_eq!((m.dev(), m.ino()), (again.dev(), again.ino()));
}

/// Rev 3.6g: `<vm_id>` as an older adapter left it under umask 002 (0775)
/// is set 0700; one others can write, or a link, is refused.
#[cfg(target_os = "linux")]
#[test]
fn a_vm_folder_follows_the_own_folder_rules() {
    let (_t, home) = home();
    let (root, base) = layout(&home);
    let state = ensure(&root, &base).unwrap();
    std::fs::create_dir(base.join("a")).unwrap();
    chmod(&base.join("a"), 0o775);
    vm_folder(&state, &base, "a").unwrap();
    assert_eq!(mode(&base.join("a")), 0o700);
    chmod(&base.join("a"), 0o777);
    let refused = message(vm_folder(&state, &base, "a").unwrap_err());
    assert!(
        refused.starts_with("VM folder `~/.iii/sandbox/workers/<vm_id>` is writable by others"),
        "{refused}"
    );
    std::os::unix::fs::symlink(base.join("a"), base.join("b")).unwrap();
    let refused = message(vm_folder(&state, &base, "b").unwrap_err());
    assert!(refused.contains("is a link"), "{refused}");
    vm_folder(&state, &base, "c").unwrap();
    assert_eq!(mode(&base.join("c")), 0o700);
}
