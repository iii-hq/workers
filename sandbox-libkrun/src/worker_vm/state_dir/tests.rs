// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;

thread_local! {
    /// Runs once in `remade`, between its read and its rename.
    pub(super) static BEFORE_SWAP: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        std::cell::RefCell::new(None);
}

#[cfg(target_os = "linux")]
fn mode(path: &Path) -> u32 {
    std::fs::symlink_metadata(path).unwrap().mode() & 0o7777
}

#[cfg(unix)]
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

/// Round 4: `home_folders`, the one walk of the 3.6d rule, by real folders:
/// a sticky `~/.iii` passes (review F1), and group write with a private
/// group (decision 3); write by others without the sticky bit, or another
/// owner above, refuse with no path.
#[test]
fn home_folders_hold_home_iii_to_the_host_rule() {
    let t = private_tempdir();
    let iii = t.path().join(".iii");
    private_dirs(&iii).unwrap();
    let group = private_group(std::fs::metadata(&iii).unwrap().gid());
    for (mode, ok) in [
        (0o775, group),
        (0o777, false),
        (0o1777, true),
        (0o700, true),
    ] {
        std::fs::set_permissions(&iii, Permissions::from_mode(mode)).unwrap();
        assert_eq!(home_folders(&iii).is_ok(), ok, "{mode:o}");
    }
    let me = unsafe { libc::geteuid() };
    if me != 0 {
        WALK_EUID.set(Some(me + 1));
        let foreign = home_folders(&iii);
        WALK_EUID.set(None);
        let text = foreign.unwrap_err().to_string();
        assert!(
            text.starts_with("a folder above `~/.iii` is owned by another user"),
            "{text}"
        );
        assert!(!text.contains(t.path().to_str().unwrap()), "{text}");
    }
}

/// Decision 3: on the lib and cache paths (`home_folders`), a `$HOME` or
/// `~/.iii` that its group can write passes only when `private_group` (the
/// M1 rule) says that group is private. Any other group, and a group the
/// real lookup does not hold private, is refused with the remedy and no
/// path; a folder without group write passes. The group set on the record
/// is not this user's number, so a uid passed for the gid fails.
#[test]
fn home_folders_hold_a_group_writable_home_to_a_private_group() {
    let t = private_tempdir();
    let home = t.path().join("home");
    let iii = home.join(".iii");
    private_dirs(&iii).unwrap();
    let group = unsafe { libc::geteuid() } + 7;
    let check = |private: Option<u32>| {
        PRIVATE_GID.set(private);
        HOME_GID.set(Some(group));
        let out = home_folders(&iii).map(drop).map_err(|e| e.to_string());
        HOME_GID.set(None);
        PRIVATE_GID.set(None);
        out
    };
    for (dir, name, shown) in [(&home, "`$HOME`", "$HOME"), (&iii, "`~/.iii`", "~/.iii")] {
        let shared = Err(format!(
            "{name} is writable by a group that other users share; run `chmod g-w {shown}`"
        ));
        for lax in [0o770, 0o775, 0o2775] {
            chmod(dir, lax);
            assert_eq!(check(Some(group)), Ok(()), "{name} {lax:o}");
            assert_eq!(check(Some(group + 1)), shared, "{name} {lax:o}");
            // The real lookup: not this user's group, so not private.
            assert_eq!(check(None), shared, "{name} {lax:o}");
        }
        for plain in [0o755, 0o750, 0o700] {
            chmod(dir, plain);
            assert_eq!(check(Some(group + 1)), Ok(()), "{name} {plain:o}");
        }
    }
}

/// Review F1: a sticky folder of root or this user passes `group_fault`
/// whatever its group; one of another owner, and one without the sticky
/// bit, are held to the private group as before.
#[test]
fn group_fault_trusts_a_sticky_folder_of_root_or_this_user() {
    let (me, other, gid) = (1000, 1001, 0);
    let shared = Some("is writable by a group that other users share".to_string());
    for owner in [0, me] {
        assert_eq!(
            group_fault(0o41777, owner, gid, me, |_| false),
            None,
            "{owner}"
        );
        assert_eq!(
            group_fault(0o41770, owner, gid, me, |_| false),
            None,
            "{owner}"
        );
    }
    assert_eq!(group_fault(0o41777, other, gid, me, |_| false), shared);
    for owner in [0, me] {
        assert_eq!(
            group_fault(0o40777, owner, gid, me, |_| false),
            shared,
            "{owner}"
        );
        assert_eq!(
            group_fault(0o40775, owner, gid, me, |_| false),
            shared,
            "{owner}"
        );
    }
    assert_eq!(group_fault(0o40775, me, gid, me, |g| g == gid), None);
    assert_eq!(group_fault(0o41755, other, gid, me, |_| false), None);
}

/// Review F1: a 1777 home (`/tmp` when HOME is unset and the uid has no
/// passwd home) of this user passes `home_folders` with a group that is
/// not private, and so does a sticky `~/.iii`.
#[test]
fn a_sticky_home_of_this_user_passes_with_a_shared_group() {
    let t = private_tempdir();
    let home = t.path().join("home");
    let iii = home.join(".iii");
    private_dirs(&iii).unwrap();
    let group = unsafe { libc::geteuid() } + 7;
    let check = || {
        PRIVATE_GID.set(Some(group + 1));
        HOME_GID.set(Some(group));
        let out = home_folders(&iii).map(drop).map_err(|e| e.to_string());
        HOME_GID.set(None);
        PRIVATE_GID.set(None);
        out
    };
    for (dir, sticky, plain, name, shown) in [
        (&home, 0o1777, 0o775, "`$HOME`", "$HOME"),
        (&iii, 0o1770, 0o770, "`~/.iii`", "~/.iii"),
    ] {
        chmod(dir, sticky);
        assert_eq!(check(), Ok(()), "{dir:?}");
        chmod(dir, plain);
        let shared = Err(format!(
            "{name} is writable by a group that other users share; run `chmod g-w {shown}`"
        ));
        assert_eq!(check(), shared, "{dir:?}");
        chmod(dir, 0o700);
    }
}

/// Review G3: `.iii` is resolved from the `$HOME` the walk holds, not by a
/// new walk by path: a `$HOME` swapped after its check does not change the
/// `~/.iii` that is checked.
#[test]
fn home_iii_is_resolved_from_the_held_home() {
    fn swap(path: &Path) {
        let old = path.with_file_name("home.old");
        if path.file_name() == Some("home".as_ref()) && !old.exists() {
            std::fs::rename(path, &old).unwrap();
            std::fs::create_dir(path).unwrap();
        }
    }
    let t = private_tempdir();
    let home = t.path().canonicalize().unwrap().join("home");
    private_dirs(&home.join(".iii")).unwrap();
    BEFORE_GROUP.set(Some(swap));
    let out = home_folders(&home.join(".iii"))
        .map(drop)
        .map_err(|e| e.to_string());
    BEFORE_GROUP.set(None);
    assert_eq!(out, Ok(()));
    assert!(home.with_file_name("home.old").join(".iii").is_dir());
    assert!(!home.join(".iii").exists(), "the new `$HOME` has no `.iii`");
}

/// Review G2: a `~/.iii` that resolves to `/`, by an absolute link or by a
/// relative one up past `/`, is refused with no path, not a panic.
#[test]
fn a_home_iii_that_resolves_to_the_root_is_refused() {
    let t = private_tempdir();
    let home = t.path().join("home");
    private_dirs(&home).unwrap();
    let iii = home.join(".iii");
    let up = PathBuf::from("..").join("../".repeat(home.components().count()));
    for target in [PathBuf::from("/"), up] {
        let _ = std::fs::remove_file(&iii);
        std::os::unix::fs::symlink(&target, &iii).unwrap();
        let out = home_folders(&iii).map(drop).map_err(|e| e.to_string());
        assert_eq!(
            out,
            Err("`~/.iii` is the root folder `/`".into()),
            "{target:?}"
        );
    }
}

/// Review F2: when `~/.iii` is a link, the folder that holds the resolved
/// `~/.iii` and each folder that holds a link on its chain also take
/// `group_rule`: one of a shared group that can write there could rename
/// `~/.iii` or a link and put their own folder in its place. The review's
/// probe (a 0700 home, a 0775 `store` of a shared group, `~/.iii ->
/// store/iii`), the same by a relative link, through an intermediate link in
/// `hop`, and through a folder link in `hop`.
#[test]
fn home_folders_hold_every_folder_on_the_iii_chain_to_the_group_rule() {
    let t = private_tempdir();
    let top = t.path().canonicalize().unwrap();
    let (home, store, hop) = (top.join("home"), top.join("store"), top.join("hop"));
    for dir in [&home, &store.join("iii"), &hop] {
        private_dirs(dir).unwrap();
    }
    std::os::unix::fs::symlink(store.join("iii"), hop.join("iii")).unwrap();
    std::os::unix::fs::symlink(&store, hop.join("dl")).unwrap();
    let iii = home.join(".iii");
    let group = unsafe { libc::geteuid() } + 7;
    let check = || {
        PRIVATE_GID.set(Some(group + 1));
        HOME_GID.set(Some(group));
        let out = home_folders(&iii).map(drop).map_err(|e| e.to_string());
        HOME_GID.set(None);
        PRIVATE_GID.set(None);
        out
    };
    let shared = Err(
        "a folder that holds `~/.iii` or a link to it is writable by a group that \
                      other users share; run `chmod g-w` on that folder (the warning log names \
                      it)"
        .to_string(),
    );
    for (target, lax) in [
        (store.join("iii"), &store),
        (PathBuf::from("../store/iii"), &store),
        (hop.join("iii"), &hop),
        (hop.join("iii"), &store),
        (hop.join("dl/iii"), &hop),
        (hop.join("dl/iii"), &store),
    ] {
        let _ = std::fs::remove_file(&iii);
        std::os::unix::fs::symlink(&target, &iii).unwrap();
        assert_eq!(check(), Ok(()), "{target:?}");
        chmod(lax, 0o775);
        let out = check();
        chmod(lax, 0o700);
        assert_eq!(out, shared, "{target:?} {lax:?}");
    }
}

/// Review F6: `group_rule` reads the folder the walk holds, not its path. A
/// folder its group can write, put at the path of `~/.iii` after the walk,
/// is not the one checked; on a new walk it is refused.
#[test]
fn the_group_rule_reads_the_held_folder_not_its_path() {
    fn swap(path: &Path) {
        let old = path.with_file_name(".iii.old");
        if path.file_name() == Some(".iii".as_ref()) && !old.exists() {
            std::fs::rename(path, &old).unwrap();
            std::fs::create_dir(path).unwrap();
            std::fs::set_permissions(path, Permissions::from_mode(0o770)).unwrap();
        }
    }
    let t = private_tempdir();
    let iii = t.path().canonicalize().unwrap().join("home/.iii");
    private_dirs(&iii).unwrap();
    let group = unsafe { libc::geteuid() } + 7;
    let check = |hook: Option<fn(&Path)>| {
        PRIVATE_GID.set(Some(group + 1));
        HOME_GID.set(Some(group));
        BEFORE_GROUP.set(hook);
        let out = home_folders(&iii).map(drop).map_err(|e| e.to_string());
        BEFORE_GROUP.set(None);
        HOME_GID.set(None);
        PRIVATE_GID.set(None);
        out
    };
    assert_eq!(check(Some(swap)), Ok(()));
    assert!(
        iii.with_file_name(".iii.old").is_dir(),
        "the folder was swapped"
    );
    assert_eq!(
        check(None),
        Err(
            "`~/.iii` is writable by a group that other users share; run `chmod g-w ~/.iii`".into()
        )
    );
}

/// Review round 2: a linked `~/.iii` takes the rule on both chains: the
/// folders that hold the link (`$HOME` and above) and the folders of its
/// target. Under a sane `$HOME` it passes, as an absolute or a relative link.
#[test]
fn a_linked_home_iii_takes_the_rule_on_both_chains() {
    let t = private_tempdir();
    let top = t.path().canonicalize().unwrap();
    let (home, store) = (top.join("home"), top.join("store"));
    let iii = home.join(".iii");
    private_dirs(&home).unwrap();
    private_dirs(&store.join("iii/lib")).unwrap();
    let open = "is writable by others without the sticky bit; check its contents, then chmod o-w";
    for target in [store.join("iii"), PathBuf::from("../store/iii")] {
        let _ = std::fs::remove_file(&iii);
        std::os::unix::fs::symlink(&target, &iii).unwrap();
        let (_, resolved) = host_walk(&iii, "`~/.iii`", "a folder above `~/.iii`", true).unwrap();
        assert_eq!(resolved, store.join("iii"), "{target:?}");
        assert!(crate::cli::firmware::resolve::lib_dir_fault(&iii.join("lib")).is_none());
        for (folder, name) in [
            (&home, "a folder above `~/.iii`"),
            (&store, "a folder above `~/.iii`"),
            (&store.join("iii"), "`~/.iii`"),
        ] {
            chmod(folder, 0o777);
            let refused = home_folders(&iii).map(drop).map_err(|e| e.to_string());
            let lib = crate::cli::firmware::resolve::lib_dir_fault(&iii.join("lib"));
            chmod(folder, 0o700);
            assert_eq!(
                refused,
                Err(format!("{name} {open}")),
                "{target:?} {folder:?}"
            );
            assert!(lib.is_some(), "{target:?} {folder:?}");
        }
    }
    // A loop of links is an error, not a hang.
    std::fs::remove_file(&iii).unwrap();
    std::os::unix::fs::symlink(".iii", &iii).unwrap();
    assert!(home_folders(&iii).is_err());
}

/// Review round 5: a link in a sticky folder that others can write is
/// followed only when this user, root or the folder's owner owns it (the
/// kernel's `protected_symlinks` rule). Links in other folders are not
/// held to their owner.
#[test]
fn link_owner_fault_mirrors_protected_symlinks() {
    let (me, owner, other) = (1000, 1001, 1002);
    for link in [me, 0, owner] {
        assert_eq!(link_owner_fault(link, owner, 0o41777, me), None, "{link}");
    }
    assert_eq!(
        link_owner_fault(other, owner, 0o41777, me).as_deref(),
        Some(
            "is reached through a link in a shared sticky folder that another user (uid \
             1002) owns; use a path without that link"
        )
    );
    // Review G1: a sticky folder that only the group can write is shared.
    for mode in [0o41770, 0o41775, 0o41757] {
        assert!(
            link_owner_fault(other, owner, mode, me).is_some(),
            "{mode:o}"
        );
        for link in [me, 0, owner] {
            assert_eq!(link_owner_fault(link, owner, mode, me), None, "{mode:o}");
        }
    }
    for mode in [0o40755, 0o40777, 0o40775, 0o41755] {
        assert_eq!(link_owner_fault(other, owner, mode, me), None, "{mode:o}");
    }
}

/// Review G1: a link on the `~/.iii` chain in a sticky folder that only
/// the group can write, with a group that is not private: another user's
/// link is refused (it could repoint it after the check), and this user's,
/// root's or the folder owner's passes. The review's probe: `~/.iii ->
/// shared/l -> store/iii`; and a 1770 `$HOME` whose `.iii` is another
/// user's link.
#[test]
fn a_foreign_link_in_a_group_sticky_folder_is_refused() {
    let t = private_tempdir();
    let top = t.path().canonicalize().unwrap();
    let (home, shared, store) = (top.join("home"), top.join("shared"), top.join("store"));
    for dir in [&home, &shared, &store.join("iii")] {
        private_dirs(dir).unwrap();
    }
    let iii = home.join(".iii");
    std::os::unix::fs::symlink(shared.join("l"), &iii).unwrap();
    std::os::unix::fs::symlink(store.join("iii"), shared.join("l")).unwrap();
    let me = unsafe { libc::geteuid() };
    let (other, owner, group) = (me + 1, me + 2, me + 7);
    let check = |link: Option<u32>, folder: Option<u32>| {
        PRIVATE_GID.set(Some(group + 1));
        HOME_GID.set(Some(group));
        LINK_UID.set(link);
        LINK_FOLDER_UID.set(folder);
        let out = home_folders(&iii).map(drop).map_err(|e| e.to_string());
        LINK_FOLDER_UID.set(None);
        LINK_UID.set(None);
        HOME_GID.set(None);
        PRIVATE_GID.set(None);
        out
    };
    let foreign = Err(format!(
        "`~/.iii` is reached through a link in a shared sticky folder that another user \
         (uid {other}) owns; use a path without that link"
    ));
    for mode in [0o1770, 0o1775] {
        chmod(&shared, mode);
        assert_eq!(check(Some(other), None), foreign, "{mode:o}");
        assert_eq!(check(None, None), Ok(()), "{mode:o}");
        assert_eq!(check(Some(0), None), Ok(()), "{mode:o}");
        assert_eq!(check(Some(owner), Some(owner)), Ok(()), "{mode:o}");
    }
    chmod(&shared, 0o770);
    assert!(check(Some(other), None).unwrap_err().starts_with(
        "a folder that holds `~/.iii` or a link to it is writable by a group that other users \
         share"
    ));
    chmod(&shared, 0o1777);
    assert_eq!(check(Some(other), None), foreign);
    chmod(&shared, 0o700);
    // A 1770 `$HOME` whose `.iii` is another user's link.
    std::fs::remove_file(&iii).unwrap();
    std::os::unix::fs::symlink(store.join("iii"), &iii).unwrap();
    chmod(&home, 0o1770);
    assert_eq!(check(Some(other), None), foreign);
    assert_eq!(check(None, None), Ok(()));
    chmod(&home, 0o700);
}

/// Review round 5: the walk holds each link in a shared sticky folder to
/// `link_owner_fault`, by the records of the link and of its folder: an
/// own link, root's and the folder owner's pass, another user's is refused,
/// and a refusal names no path. The folder's owner is also set to one that
/// is not this user, so the walk must pass each record to its own argument.
#[test]
fn a_link_in_a_shared_sticky_folder_takes_its_owner_rule() {
    let t = private_tempdir();
    let top = t.path().canonicalize().unwrap();
    let (shared, real) = (top.join("shared"), top.join("real"));
    private_dirs(&real).unwrap();
    std::fs::create_dir(&shared).unwrap();
    chmod(&shared, 0o1777);
    let link = shared.join("iii");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let walk = || host_walk(&link, "`~/.iii`", "a folder above `~/.iii`", true);
    assert_eq!(walk().unwrap().1, real);
    assert!(host_walk(&link, "n", "a", false).is_ok());
    let me = unsafe { libc::geteuid() };
    let (other, owner) = (me + 1, me + 2);
    let refusal = |uid: u32| {
        Err(format!(
            "`~/.iii` is reached through a link in a shared sticky folder that another \
             user (uid {uid}) owns; use a path without that link"
        ))
    };
    // (the link's owner, the folder's owner, refused)
    for (link_uid, folder_uid, refused) in [
        (Some(other), None, true),
        (Some(0), None, false),
        (None, Some(owner), false),
        (Some(owner), Some(owner), false),
        (Some(other), Some(owner), true),
        (Some(0), Some(owner), false),
    ] {
        LINK_UID.set(link_uid);
        LINK_FOLDER_UID.set(folder_uid);
        let ruled = home_folders(&link).map(drop).map_err(|e| e.to_string());
        let unruled = host_walk(&link, "n", "a", false).map(drop);
        LINK_UID.set(None);
        LINK_FOLDER_UID.set(None);
        let want = if refused { refusal(other) } else { Ok(()) };
        assert_eq!(ruled, want, "{link_uid:?} {folder_uid:?}");
        assert!(unruled.is_ok(), "{link_uid:?} {folder_uid:?}");
    }
    chmod(&shared, 0o755);
    LINK_UID.set(Some(other));
    let private = walk().map(drop);
    LINK_UID.set(None);
    assert!(private.is_ok());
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

/// Rev 3.6h: `<vm_id>` as an older adapter left it under umask 002 (0775),
/// or open to others (0777, an in-process passthrough clears the umask), is
/// set 0700 on its descriptor; a link is refused; a missing one is made 0700.
#[cfg(target_os = "linux")]
#[test]
fn a_vm_folder_is_locked_down() {
    let (_t, home) = home();
    let (root, base) = layout(&home);
    let state = ensure(&root, &base).unwrap();
    std::fs::create_dir(base.join("a")).unwrap();
    for lax in [0o775, 0o777] {
        chmod(&base.join("a"), lax);
        vm_dir_proven(&state, &base, "a").unwrap();
        assert_eq!(mode(&base.join("a")), 0o700);
    }
    std::os::unix::fs::symlink(base.join("a"), base.join("b")).unwrap();
    let refused = message(vm_dir_proven(&state, &base, "b").unwrap_err());
    assert!(refused.contains("is a link"), "{refused}");
    vm_dir_proven(&state, &base, "c").unwrap();
    assert_eq!(mode(&base.join("c")), 0o700);
}

/// What `plant` leaves at a name: a link to `target`, a FIFO, or a second
/// name of `target` (a file).
#[cfg(target_os = "linux")]
fn plant(at: &Path, how: &str, target: &Path) {
    match how {
        "link" => std::os::unix::fs::symlink(target, at).unwrap(),
        "fifo" => nix::unistd::mkfifo(at, Mode::S_IRWXU).unwrap(),
        "hard" => std::fs::hard_link(target, at).unwrap(),
        _ => unreachable!(),
    }
}

/// Every path under `dir` with its bytes and mode.
#[cfg(target_os = "linux")]
fn snapshot(dir: &Path) -> Vec<(PathBuf, Option<Vec<u8>>, u32)> {
    crate::worker_vm::at::tests::listing(dir)
        .into_iter()
        .map(|(p, bytes)| {
            let m = mode(&p);
            (p, bytes, m)
        })
        .collect()
}

/// Rev 3.6h: a link, a FIFO or a hard link planted at a structural entry
/// (`root`, `upper.ext4`, `state_key` in `<vm_id>`; the sealed counter and
/// its `state.json` in the state folder) is S300 that names the entry, and
/// what it names keeps its bytes and mode and gets no new names.
#[cfg(target_os = "linux")]
#[test]
fn planted_structural_entries_are_refused_and_their_targets_untouched() {
    let (_t, home) = home();
    let (root, base) = layout(&home);
    let state = ensure(&root, &base).unwrap();
    let outside = home.join("outside");
    std::fs::create_dir_all(outside.join("folder")).unwrap();
    std::fs::write(outside.join("file"), b"keep").unwrap();
    chmod(&outside.join("file"), 0o644);
    let counter = crate::worker_vm::mount_claims::SEALED_INSTANCES;
    let counter_file = format!("{counter}/state.json");
    let cases: [(&str, &[&str]); 5] = [
        ("root", &["link", "fifo"]),
        ("upper.ext4", &["link", "fifo", "hard"]),
        ("state_key", &["link", "fifo", "hard"]),
        (counter, &["link", "fifo"]),
        (&counter_file, &["link", "fifo", "hard"]),
    ];
    for (name, hows) in cases {
        for how in hows.iter().copied() {
            let in_vm = !name.starts_with(counter);
            let (folder, at) = if in_vm {
                let vm = base.join("v");
                std::fs::create_dir(&vm).unwrap();
                (vm.clone(), vm.join(name))
            } else {
                if name.contains('/') {
                    std::fs::create_dir(base.join(counter)).unwrap();
                    chmod(&base.join(counter), 0o700);
                }
                (base.clone(), base.join(name))
            };
            let target = match name == "root" || name == counter {
                true => outside.join("folder"),
                false => outside.join("file"),
            };
            let before = snapshot(&outside);
            plant(&at, how, &target);
            let refused = if in_vm {
                message(vm_dir_proven(&state, &base, "v").unwrap_err())
            } else {
                message(ensure(&root, &base).unwrap_err())
            };
            assert!(
                refused.contains(&format!("`{name}`")) && refused.ends_with("check and remove it"),
                "{name} {how}: {refused}"
            );
            assert!(!refused.contains(home.to_str().unwrap()), "{refused}");
            assert_eq!(snapshot(&outside), before, "{name} {how}");
            if in_vm {
                std::fs::remove_dir_all(&folder).unwrap();
            } else {
                std::fs::remove_dir_all(base.join(counter))
                    .or_else(|_| std::fs::remove_file(base.join(counter)))
                    .unwrap();
            }
        }
    }
}

/// Rev 3.6h: structural entries others or the group could write are made
/// private: `root` loses that write, `upper.ext4` too (the same file), and
/// a small file is made again with the same bytes, so a descriptor opened
/// for write before no longer writes the file at the name, and the log
/// rotates.
#[cfg(target_os = "linux")]
#[test]
fn group_writable_entries_are_made_private() {
    use std::io::Write;
    let (_t, home) = home();
    let (root, base) = layout(&home);
    let state = ensure(&root, &base).unwrap();
    let vm = base.join("v");
    std::fs::create_dir_all(vm.join("root")).unwrap();
    std::fs::write(vm.join("upper.ext4"), b"disk").unwrap();
    std::fs::write(vm.join("state_key"), b"key").unwrap();
    std::fs::write(vm.join("console.log"), b"log").unwrap();
    chmod(&vm.join("root"), 0o775);
    for file in ["upper.ext4", "state_key", "console.log"] {
        chmod(&vm.join(file), 0o664);
    }
    let disk = std::fs::metadata(vm.join("upper.ext4")).unwrap().ino();
    let mut held = std::fs::OpenOptions::new()
        .write(true)
        .open(vm.join("state_key"))
        .unwrap();
    vm_dir_proven(&state, &base, "v").unwrap();
    // A start decides on `root` (`root_proven`, review H1).
    assert_eq!(mode(&vm.join("root")), 0o775);
    assert_eq!(mode(&vm.join("upper.ext4")), 0o600);
    assert_eq!(
        std::fs::metadata(vm.join("upper.ext4")).unwrap().ino(),
        disk
    );
    for file in ["state_key", "console.log"] {
        assert_eq!(mode(&vm.join(file)), 0o600, "{file}");
    }
    held.write_all(b"forged").unwrap();
    assert_eq!(std::fs::read(vm.join("state_key")).unwrap(), b"key");
    // The log rotates whole (review L7).
    assert_eq!(std::fs::read(vm.join("console.log.1")).unwrap(), b"log");
    assert_eq!(mode(&vm.join("console.log.1")), 0o600);
    assert!(std::fs::read(vm.join("console.log")).unwrap().is_empty());
}

/// Review L7: a lax log of an older adapter, of any size, rotates whole:
/// every byte in `console.log.1` (0600, the same file), a new empty 0600
/// `console.log`, and a descriptor opened before writes only the rotated
/// file. A lax `console.log.1` alone is set 0600. The refusal of a VM
/// folder names the VM.
#[cfg(target_os = "linux")]
#[test]
fn a_lax_log_rotates_whole() {
    use std::io::Write;
    let (_t, home) = home();
    let (root, base) = layout(&home);
    let state = ensure(&root, &base).unwrap();
    let vm = base.join("v");
    std::fs::create_dir(&vm).unwrap();
    let log: Vec<u8> = (0..25 * 1024 * 1024 / 16)
        .flat_map(|i: u32| format!("line {i:010}\n").into_bytes())
        .collect();
    std::fs::write(vm.join("console.log"), &log).unwrap();
    std::fs::write(vm.join("console.log.1"), b"older").unwrap();
    chmod(&vm.join("console.log"), 0o644);
    let ino = std::fs::metadata(vm.join("console.log")).unwrap().ino();
    let mut held = std::fs::OpenOptions::new()
        .append(true)
        .open(vm.join("console.log"))
        .unwrap();
    vm_dir_proven(&state, &base, "v").unwrap();
    let old = vm.join("console.log.1");
    assert_eq!(std::fs::metadata(&old).unwrap().ino(), ino);
    assert_eq!(mode(&old), 0o600);
    assert!(std::fs::read(&old).unwrap() == log);
    assert_eq!(mode(&vm.join("console.log")), 0o600);
    assert_eq!(std::fs::metadata(vm.join("console.log")).unwrap().len(), 0);
    held.write_all(b"late\n").unwrap();
    assert_eq!(std::fs::metadata(vm.join("console.log")).unwrap().len(), 0);

    chmod(&old, 0o640);
    std::fs::remove_file(vm.join("console.log")).unwrap();
    vm_dir_proven(&state, &base, "v").unwrap();
    assert_eq!(mode(&old), 0o600);
    assert_eq!(std::fs::metadata(&old).unwrap().ino(), ino);
    assert!(!vm.join("console.log").exists());

    std::fs::remove_dir_all(&vm).unwrap();
    std::os::unix::fs::symlink(&home, &vm).unwrap();
    let refused = message(vm_dir_proven(&state, &base, "v").unwrap_err());
    assert!(refused.starts_with("VM v: VM folder"), "{refused}");
}

/// Rev 3.6h: a destroy's walk (`reach`) refuses a linked claims folder too,
/// before `launch_key` reads below it, and changes no mode. Review L6: it
/// refuses a claims folder or counter file that others could write.
#[cfg(target_os = "linux")]
#[test]
fn reach_refuses_a_linked_claims_folder() {
    let (_t, home) = home();
    let (root, base) = layout(&home);
    ensure(&root, &base).unwrap();
    let outside = home.join("outside");
    std::fs::create_dir(&outside).unwrap();
    let claims = crate::worker_vm::mount_claims::SEALS;
    std::os::unix::fs::symlink(&outside, base.join(claims)).unwrap();
    let refused = message(reach(&root, &base).unwrap_err());
    assert!(
        refused.contains(&format!("`{claims}` is not a folder")),
        "{refused}"
    );
    std::fs::remove_file(base.join(claims)).unwrap();
    std::fs::create_dir(base.join(claims)).unwrap();
    chmod(&base.join(claims), 0o770);
    reach(&root, &base).unwrap();
    assert_eq!(mode(&base.join(claims)), 0o770);
    chmod(&base.join(claims), 0o707);
    let refused = message(reach(&root, &base).unwrap_err());
    assert!(
        refused.contains(&format!("`{claims}` could be written by other users")),
        "{refused}"
    );
    assert_eq!(mode(&base.join(claims)), 0o707);
    chmod(&base.join(claims), 0o700);
    let counter = crate::worker_vm::mount_claims::SEALED_INSTANCES;
    std::fs::create_dir(base.join(counter)).unwrap();
    std::fs::write(base.join(counter).join("state.json"), "{}").unwrap();
    chmod(&base.join(counter).join("state.json"), 0o666);
    let refused = message(reach(&root, &base).unwrap_err());
    assert!(
        refused.contains("could be written by other users"),
        "{refused}"
    );
    // A start makes both private.
    ensure(&root, &base).unwrap();
    reach(&root, &base).unwrap();
}

#[cfg(target_os = "linux")]
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// A group lookup that finds a shared group.
#[cfg(target_os = "linux")]
const SHARED: fn(u32) -> bool = |_| false;

/// Review H1: an overlay `root` that a shared group could write, with a planted
/// folder, moves aside whole; the new `root` (0755) holds only the data
/// disk, the same inode and bytes, at 0600. The next lax one takes the next
/// free name.
#[cfg(target_os = "linux")]
#[test]
fn a_lax_root_is_replaced_and_its_disk_carried() {
    let (_t, home) = home();
    let (root, base) = layout(&home);
    let state = ensure(&root, &base).unwrap();
    let vm = base.join("v");
    std::fs::create_dir_all(vm.join("root/planted")).unwrap();
    std::fs::write(vm.join("root/planted/init.krun"), "planted").unwrap();
    std::fs::write(vm.join("root/upper.ext4"), "disk").unwrap();
    chmod(&vm.join("root"), 0o775);
    chmod(&vm.join("root/upper.ext4"), 0o664);
    let disk = std::fs::metadata(vm.join("root/upper.ext4")).unwrap().ino();
    let dir = vm_dir_proven(&state, &base, "v").unwrap();
    let note = root_proven_with(&dir, &base, "v", true, &SHARED)
        .unwrap()
        .unwrap();
    assert!(
        note.contains("`~/.iii/sandbox/workers/<vm_id>/root.replaced`")
            && note.ends_with("with its data disk"),
        "{note}"
    );
    assert_eq!(names(&vm.join("root")), ["upper.ext4"]);
    assert_eq!(mode(&vm.join("root")), 0o755);
    let upper = vm.join("root/upper.ext4");
    assert_eq!(std::fs::metadata(&upper).unwrap().ino(), disk);
    assert_eq!(std::fs::read(&upper).unwrap(), b"disk");
    assert_eq!(mode(&upper), 0o600);
    assert_eq!(
        std::fs::read(vm.join("root.replaced/planted/init.krun")).unwrap(),
        b"planted"
    );
    // A kept `root` stays; a lax one again goes to the next free name.
    assert_eq!(root_proven(&dir, &base, "v", true).unwrap(), None);
    chmod(&vm.join("root"), 0o757);
    let note = root_proven(&dir, &base, "v", true).unwrap().unwrap();
    assert!(note.contains("/root.replaced.1`"), "{note}");
    assert_eq!(std::fs::metadata(&upper).unwrap().ino(), disk);
}

/// Review H1: a legacy clone `root` that a shared group could write stays
/// aside whole, its disk in it (a legacy start clears the new `root` for its
/// clone), and an empty `root` takes its place. An overlay start does not
/// carry a disk with two names either: it stays aside, and the note says so.
#[cfg(target_os = "linux")]
#[test]
fn a_lax_legacy_root_stays_aside() {
    let (_t, home) = home();
    let (root, base) = layout(&home);
    let state = ensure(&root, &base).unwrap();
    let vm = base.join("v");
    for d in ["root/bin", "root/usr/lib"] {
        std::fs::create_dir_all(vm.join(d)).unwrap();
    }
    std::fs::write(vm.join("root/bin/sh"), "shell").unwrap();
    std::fs::write(vm.join("root/upper.ext4"), "disk").unwrap();
    chmod(&vm.join("root"), 0o775);
    let dir = vm_dir_proven(&state, &base, "v").unwrap();
    let note = root_proven_with(&dir, &base, "v", false, &SHARED)
        .unwrap()
        .unwrap();
    assert!(note.ends_with("; its `upper.ext4` stays there"), "{note}");
    assert!(names(&vm.join("root")).is_empty());
    assert_eq!(mode(&vm.join("root")), 0o755);
    assert_eq!(
        std::fs::read(vm.join("root.replaced/bin/sh")).unwrap(),
        b"shell"
    );
    assert_eq!(
        std::fs::read(vm.join("root.replaced/upper.ext4")).unwrap(),
        b"disk"
    );

    std::fs::write(vm.join("root/upper.ext4"), "disk").unwrap();
    std::fs::hard_link(vm.join("root/upper.ext4"), home.join("second")).unwrap();
    chmod(&vm.join("root"), 0o777);
    let note = root_proven(&dir, &base, "v", true).unwrap().unwrap();
    assert!(note.contains("one name and stays there"), "{note}");
    assert!(names(&vm.join("root")).is_empty());
    assert!(vm.join("root.replaced.1/upper.ext4").is_file());
}

/// Review H1: a missing `root` is made 0755; a kept `root` with a top-level
/// entry of another user is refused (S300). The chown needs root.
#[cfg(target_os = "linux")]
#[test]
fn a_root_entry_of_another_user_is_refused() {
    let (_t, home) = home();
    let (root, base) = layout(&home);
    let state = ensure(&root, &base).unwrap();
    let dir = vm_dir_proven(&state, &base, "v").unwrap();
    assert_eq!(root_proven(&dir, &base, "v", true).unwrap(), None);
    let made = base.join("v/root");
    assert_eq!(mode(&made), 0o755);
    if unsafe { libc::geteuid() } != 0 {
        return;
    }
    std::fs::write(made.join("theirs"), "x").unwrap();
    std::os::unix::fs::lchown(made.join("theirs"), Some(65534), None).unwrap();
    let refused = message(root_proven(&dir, &base, "v", true).unwrap_err());
    assert_eq!(
        refused,
        "VM v: `root/theirs` is not yours; check and remove it"
    );
}

/// Review M4: exact modes. Adapter folders an older adapter left 0755 under
/// umask 022 become 0700; a 0644 data disk becomes 0600, the same file; a
/// 0644 small file is made again, so a read descriptor opened before no
/// longer sees what is written at the name.
#[cfg(target_os = "linux")]
#[test]
fn readable_entries_get_exact_modes() {
    use std::io::Read;
    let (_t, home) = home();
    let (root, base) = layout(&home);
    let vm = base.join("v");
    std::fs::create_dir_all(vm.join("root")).unwrap();
    // Explicit modes: an in-process passthrough may have cleared the umask.
    for dir in [&home.join(".iii"), &root, &base, &vm] {
        chmod(dir, 0o755);
    }
    std::fs::write(vm.join("upper.ext4"), b"disk").unwrap();
    std::fs::write(vm.join("root/upper.ext4"), b"old disk").unwrap();
    std::fs::write(vm.join("state_key"), b"key").unwrap();
    for file in ["upper.ext4", "root/upper.ext4", "state_key"] {
        chmod(&vm.join(file), 0o644);
    }
    chmod(&vm.join("root"), 0o755);
    let disks =
        ["upper.ext4", "root/upper.ext4"].map(|f| std::fs::metadata(vm.join(f)).unwrap().ino());
    let mut held = std::fs::File::open(vm.join("state_key")).unwrap();

    let state = ensure(&root, &base).unwrap();
    let dir = vm_dir_proven(&state, &base, "v").unwrap();
    overlay_upper_proven(&dir, &base, "v").unwrap();
    for dir in [&root, &base, &vm] {
        assert_eq!(mode(dir), 0o700, "{}", dir.display());
    }
    assert_eq!(mode(&vm.join("root")), 0o755);
    for (file, ino) in ["upper.ext4", "root/upper.ext4"].iter().zip(disks) {
        assert_eq!(mode(&vm.join(file)), 0o600, "{file}");
        assert_eq!(std::fs::metadata(vm.join(file)).unwrap().ino(), ino);
    }
    assert_eq!(mode(&vm.join("state_key")), 0o600);
    std::fs::write(vm.join("state_key"), b"new").unwrap();
    let mut seen = String::new();
    held.read_to_string(&mut seen).unwrap();
    assert_eq!(seen, "key");
}

/// Review L1: the fix of a small file runs without the flock. Its temporary
/// file has a name of its own (none is left), and a writer that replaces
/// the file between the read and the rename wins: its bytes stay.
#[cfg(target_os = "linux")]
#[test]
fn a_fix_never_undoes_a_writer() {
    let (_t, home) = home();
    let (root, base) = layout(&home);
    let state = ensure(&root, &base).unwrap();
    let vm = base.join("v");
    std::fs::create_dir_all(&vm).unwrap();
    std::fs::write(vm.join("state.json"), br#"{"instance":3}"#).unwrap();
    chmod(&vm.join("state.json"), 0o644);
    let dir = vm_dir_proven(&state, &base, "v").unwrap();
    let writer = dir.try_clone().unwrap();
    chmod(&vm.join("state.json"), 0o644);
    BEFORE_SWAP.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            crate::worker_vm::at::replace_file(&writer, "state.json", br#"{"instance":4}"#)
                .unwrap();
        }));
    });
    vm_dir_proven(&state, &base, "v").unwrap();
    assert_eq!(
        std::fs::read(vm.join("state.json")).unwrap(),
        br#"{"instance":4}"#
    );
    assert_eq!(mode(&vm.join("state.json")), 0o600);
    let left: Vec<_> = names(&vm)
        .into_iter()
        .filter(|n| n.ends_with(".private"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

/// Review M2: a log that another proof or a new instance put at
/// `console.log` between the open and the rename is never rotated in the
/// place of the lax one: it stays, and so does `console.log.1`.
#[cfg(target_os = "linux")]
#[test]
fn a_rotation_moves_only_the_file_it_opened() {
    let (_t, home) = home();
    let (root, base) = layout(&home);
    let state = ensure(&root, &base).unwrap();
    let vm = base.join("v");
    std::fs::create_dir_all(&vm).unwrap();
    std::fs::write(vm.join("console.log"), "lax").unwrap();
    std::fs::write(vm.join("console.log.1"), "older").unwrap();
    chmod(&vm.join("console.log"), 0o644);
    chmod(&vm.join("console.log.1"), 0o600);
    let writer = std::fs::File::open(&vm).unwrap();
    BEFORE_SWAP.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            let mut log = crate::worker_vm::at::fresh_file(&writer, "console.log", 0o600).unwrap();
            std::io::Write::write_all(&mut log, b"new instance").unwrap();
        }));
    });
    vm_dir_proven(&state, &base, "v").unwrap();
    assert_eq!(
        std::fs::read(vm.join("console.log")).unwrap(),
        b"new instance"
    );
    assert_eq!(std::fs::read(vm.join("console.log.1")).unwrap(), b"older");
    assert_eq!(mode(&vm.join("console.log")), 0o600);
}

/// Review H1 amendment: a `root` with group write of this user's private
/// group stays, set to 0755, the same folder; of a shared group, or after a
/// failed lookup, it moves aside. Other write always moves it aside. Review
/// M1: so does a group that is another account's primary group, or one
/// whose accounts cannot be read.
#[cfg(target_os = "linux")]
#[test]
fn a_private_group_root_stays_and_others_move_aside() {
    let (_t, home) = home();
    let (root, base) = layout(&home);
    let state = ensure(&root, &base).unwrap();
    let vm = base.join("v");
    let made = vm.join("root");
    let account = |gid, user: Option<&str>| Account {
        euid: gid,
        egid: gid,
        user: user.map(Into::into),
        group: Some(("u".into(), vec![])),
    };
    let failed = |gid| private_group_of(gid, &account(gid, None), || Some(false));
    // `useradd -g u bob`: bob is in no `gr_mem`.
    let primary = |gid| private_group_of(gid, &account(gid, Some("u")), || Some(true));
    let unread = |gid| private_group_of(gid, &account(gid, Some("u")), || None);
    let own = |gid| private_group_of(gid, &account(gid, Some("u")), || Some(false));
    type Lookup<'a> = &'a dyn Fn(u32) -> bool;
    let cases: [(u32, Lookup, bool); 8] = [
        (0o775, &|_| true, true),
        (0o775, &SHARED, false),
        (0o775, &failed, false),
        (0o775, &primary, false),
        (0o775, &unread, false),
        (0o775, &own, true),
        (0o757, &|_| true, false),
        (0o777, &|_| true, false),
    ];
    for (i, (m, private, kept)) in cases.into_iter().enumerate() {
        std::fs::create_dir_all(made.join("bin")).unwrap();
        std::fs::write(made.join("bin/sh"), "sh").unwrap();
        chmod(&made, m);
        let ino = std::fs::metadata(&made).unwrap().ino();
        let dir = vm_dir_proven(&state, &base, "v").unwrap();
        let note = root_proven_with(&dir, &base, "v", true, private).unwrap();
        assert_eq!(note.is_none(), kept, "case {i}: {note:?}");
        assert_eq!(mode(&made), 0o755, "case {i}");
        let same = std::fs::metadata(&made).unwrap().ino() == ino;
        assert_eq!(same, kept, "case {i}");
        assert_eq!(made.join("bin/sh").is_file(), kept, "case {i}");
    }
    let replaced: Vec<_> = names(&vm)
        .into_iter()
        .filter(|n| n.starts_with("root.replaced"))
        .collect();
    assert_eq!(replaced.len(), 6, "{replaced:?}");
}

/// Review H1 amendment: a private group is the effective group, with the
/// user's number and name, and no other member; a failed lookup is not one.
/// Review M1: nor is the primary group of another account, or a group
/// whose accounts cannot be read; they are read only when the rest holds.
#[test]
fn a_private_group_is_the_users_own() {
    let none = || Some(false);
    let account = |euid, egid, user: Option<&str>, group: Option<(&str, &[&str])>| Account {
        euid,
        egid,
        user: user.map(Into::into),
        group: group.map(|(n, m)| (n.into(), m.iter().map(|m| m.to_string()).collect())),
    };
    let ok = account(1000, 1000, Some("u"), Some(("u", &[])));
    assert!(private_group_of(1000, &ok, none));
    assert!(private_group_of(
        1000,
        &account(1000, 1000, Some("u"), Some(("u", &["u"]))),
        none
    ));
    assert!(!private_group_of(1000, &ok, || Some(true)));
    assert!(!private_group_of(1000, &ok, || None));
    for (gid, a) in [
        (
            1000,
            account(1000, 1000, Some("u"), Some(("u", &["u", "other"]))),
        ),
        (1000, account(1000, 1000, Some("u"), Some(("staff", &[])))),
        (1000, account(1001, 1000, Some("u"), Some(("u", &[])))),
        (1000, account(1000, 1001, Some("u"), Some(("u", &[])))),
        (1001, ok),
        (1000, account(1000, 1000, None, Some(("u", &[])))),
        (1000, account(1000, 1000, Some("u"), None)),
    ] {
        let read = |gid| -> Option<bool> { panic!("accounts read for {gid}") };
        assert!(!private_group_of(gid, &a, || read(gid)), "{gid}");
    }
    // This host's accounts can be read, and the scan ends.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    assert!(others_primary(u32::MAX - 1, 0).is_some());
}

/// P17 on macOS: an access control list that lets another user write an
/// adapter folder or entry refuses the state folder; deny entries pass.
#[cfg(target_os = "macos")]
#[test]
fn an_acl_for_others_on_an_adapter_folder_is_refused() {
    let acl = |args: &[&str], path: &Path| {
        let out = std::process::Command::new("/bin/chmod")
            .args(args)
            .arg(path)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    let refused = |e: SandboxError| match e {
        SandboxError::StateFolderRefused(m) => m,
        e => panic!("not a state folder refusal: {e}"),
    };
    let t = private_tempdir();
    let home = t.path().canonicalize().unwrap();
    let root = home.join(".iii/sandbox");
    let base = root.join("workers");
    let state = ensure(&root, &base).unwrap();
    for dir in [&root, &base] {
        acl(&["+a", "everyone deny delete"], dir);
        ensure(&root, &base).unwrap();
        acl(&["+a", "everyone allow add_file"], dir);
        let m = refused(ensure(&root, &base).unwrap_err());
        assert!(m.contains("access control list"), "{m}");
        assert!(!m.contains(home.to_str().unwrap()), "names no path: {m}");
        acl(&["-N"], dir);
        ensure(&root, &base).unwrap();
    }
    let vm = vm_dir_proven(&state, &base, "vm1").unwrap();
    drop(vm);
    acl(&["+a", "staff allow delete_child"], &base.join("vm1"));
    let m = refused(vm_dir_proven(&state, &base, "vm1").unwrap_err());
    assert!(
        m.contains("VM vm1") && m.contains("access control list"),
        "{m}"
    );
}

/// Review G6 L3: an ACL entry that lets another user write `~/.iii` or a
/// folder above it refuses the state, as a lax mode does.
#[cfg(target_os = "macos")]
#[test]
fn an_acl_that_lets_others_write_a_host_folder_refuses_it() {
    let t = private_tempdir();
    let home = t.path().canonicalize().unwrap().join("home");
    let iii = home.join(".iii");
    private_dirs(&iii).unwrap();
    let acl = |args: &[&str], path: &Path| {
        let out = std::process::Command::new("/bin/chmod")
            .args(args)
            .arg(path)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let walk = || {
        host_walk(&iii, "`~/.iii`", "a folder above `~/.iii`", true)
            .map(drop)
            .map_err(|e| e.to_string())
    };
    walk().unwrap();
    for (folder, name) in [(&iii, "`~/.iii`"), (&home, "a folder above `~/.iii`")] {
        acl(
            &["+a", "everyone allow add_subdirectory,delete_child"],
            folder,
        );
        let refused = walk();
        acl(&["-N"], folder);
        let refused = refused.unwrap_err();
        assert!(
            refused.contains(&format!(
                "{name} has an access control list (ACL) that lets another user write it"
            )),
            "{refused}"
        );
    }
    // Deny entries pass (macOS sets one on every home).
    acl(&["+a", "everyone deny delete"], &home);
    walk().unwrap();
}
