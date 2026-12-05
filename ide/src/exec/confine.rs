//! Process-level write confinement for a scoped host exec
//! (`fs.exec_confinement: landlock`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The git dir a commit in `root` writes to: the common dir of a linked
/// worktree, or the `.git` directory of the repository enclosing `root`.
pub fn repo_git_dir(root: &Path) -> Option<PathBuf> {
    repo_layout(root).map(|(_, common)| common)
}

/// The (canonical) top of the worktree enclosing `root` and the common git
/// dir it commits to.
///
/// A confined exec can rewrite a `.git` inside its root, so nothing it names
/// is taken on its word: a symlinked `.git` grants nothing, and a `.git` file
/// counts only as git's `gitdir: <common>/worktrees/<id>` whose back-pointer
/// (`<id>/gitdir`) names this file. Forging that takes a write inside the
/// common dir it would grant. Anything else (a submodule too) is `None`.
pub fn repo_layout(root: &Path) -> Option<(PathBuf, PathBuf)> {
    for dir in root.ancestors() {
        let dot_git = dir.join(".git");
        let Ok(meta) = std::fs::symlink_metadata(&dot_git) else {
            continue;
        };
        let top = dir.canonicalize().ok()?;
        if meta.is_dir() {
            return Some((top, dot_git.canonicalize().ok()?));
        }
        if !meta.is_file() {
            return None;
        }
        let text = std::fs::read_to_string(&dot_git).ok()?;
        let gitdir = dir
            .join(text.strip_prefix("gitdir:")?.trim())
            .canonicalize()
            .ok()?;
        let back = std::fs::read_to_string(gitdir.join("gitdir")).ok()?;
        if gitdir.join(back.trim()).canonicalize().ok()? != dot_git.canonicalize().ok()? {
            return None;
        }
        let worktrees = gitdir.parent()?;
        let common = worktrees.parent()?;
        let is_git_dir = worktrees.file_name()? == "worktrees"
            && common.join("HEAD").is_file()
            && common.join("objects").is_dir();
        return is_git_dir.then(|| (top, common.to_path_buf()));
    }
    None
}

/// The linked worktrees git has registered in `common`, as admin dir
/// (`<common>/worktrees/<id>`, which `git worktree move` keeps) to canonical
/// top. Each is kept only when its own `.git` file leads back to `common`
/// ([`repo_layout`]): an admin entry alone cannot name an arbitrary directory.
pub fn linked_worktrees(common: &Path) -> BTreeMap<PathBuf, PathBuf> {
    let Ok(entries) = std::fs::read_dir(common.join("worktrees")) else {
        return BTreeMap::new();
    };
    entries
        .flatten()
        .filter_map(|admin| {
            let admin = admin.path();
            let text = std::fs::read_to_string(admin.join("gitdir")).ok()?;
            let top = admin.join(text.trim()).parent()?.canonicalize().ok()?;
            let is_file = std::fs::symlink_metadata(top.join(".git")).ok()?.is_file();
            (is_file && repo_layout(&top) == Some((top.clone(), common.to_path_buf())))
                .then_some((admin, top))
        })
        .collect()
}

/// Every path a confined exec may write under: the (canonical) scope root and
/// grants, the root's git dir, and the operator's `fs.exec_writable` entries.
/// A `~/` entry expands against `home` (dropped without one); an entry that
/// does not exist is skipped.
pub fn writable_roots(
    scope_root: &Path,
    grants: &[PathBuf],
    extra: &[String],
    home: Option<&Path>,
) -> Vec<PathBuf> {
    let mut roots = vec![scope_root.to_path_buf()];
    roots.extend(grants.iter().cloned());
    roots.extend(repo_git_dir(scope_root));
    for entry in extra {
        let path = match (entry.strip_prefix("~/"), home) {
            (Some(rest), Some(home)) => home.join(rest),
            (Some(_), None) => continue,
            (None, _) => PathBuf::from(entry),
        };
        if let Ok(canon) = path.canonicalize() {
            roots.push(canon);
        }
    }
    roots.sort();
    roots.dedup();
    roots
}

/// S-code of a scoped exec refused because its confinement cannot be applied.
pub const UNAVAILABLE_CODE: &str = "S222";

/// The fail-closed refusal. It leads with its S-code because `exec_bg`
/// returns spawn failures as plain strings; `shell::exec` lifts the code back
/// out (see `host::host_exec_error`).
pub fn unavailable(reason: impl std::fmt::Display) -> String {
    format!(
        "{UNAVAILABLE_CODE}: exec confinement unavailable: {reason}; \
         set fs.exec_confinement: off to run unconfined"
    )
}

/// Confine `cmd`'s writes to `write_roots`. The ruleset is built here, in the
/// parent, so every failure is an error before anything runs.
#[cfg(target_os = "linux")]
pub fn apply(cmd: &mut tokio::process::Command, write_roots: &[PathBuf]) -> Result<(), String> {
    use std::os::fd::AsFd;
    let ruleset = landlock::ruleset(write_roots)?;
    // SAFETY: the hook runs in the forked child before exec and only makes
    // raw syscalls, which are async-signal-safe.
    unsafe {
        cmd.pre_exec(move || landlock::restrict_self(ruleset.as_fd()));
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn apply(_cmd: &mut tokio::process::Command, _write_roots: &[PathBuf]) -> Result<(), String> {
    Err(unavailable("Landlock needs Linux"))
}

#[cfg(all(test, windows))]
#[test]
fn windows_scoped_exec_is_refused_before_spawn() {
    let root = tempfile::tempdir().unwrap();
    let mut command = tokio::process::Command::new("cmd.exe");
    let error = apply(&mut command, &[root.path().to_owned()]).unwrap_err();
    assert!(error.starts_with("S222:"), "{error}");
}

/// Landlock through raw syscalls (no crate): write rights only, so reads stay
/// open. See `Documentation/userspace-api/landlock.rst` for the constants.
#[cfg(target_os = "linux")]
pub(crate) mod landlock {
    use std::fs::OpenOptions;
    use std::io;
    use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::PathBuf;

    use super::unavailable;

    const ACCESS_FS_WRITE_FILE: u64 = 1 << 1;
    const ACCESS_FS_REMOVE_DIR: u64 = 1 << 4;
    const ACCESS_FS_REMOVE_FILE: u64 = 1 << 5;
    const ACCESS_FS_MAKE_CHAR: u64 = 1 << 6;
    const ACCESS_FS_MAKE_DIR: u64 = 1 << 7;
    const ACCESS_FS_MAKE_REG: u64 = 1 << 8;
    const ACCESS_FS_MAKE_SOCK: u64 = 1 << 9;
    const ACCESS_FS_MAKE_FIFO: u64 = 1 << 10;
    const ACCESS_FS_MAKE_BLOCK: u64 = 1 << 11;
    const ACCESS_FS_MAKE_SYM: u64 = 1 << 12;
    /// ABI 2: link or rename into another directory.
    pub(crate) const ACCESS_FS_REFER: u64 = 1 << 13;
    /// ABI 3: truncate(2) and `O_TRUNC`.
    pub(crate) const ACCESS_FS_TRUNCATE: u64 = 1 << 14;
    /// The rights a rule on a non-directory may carry.
    const FILE_RIGHTS: u64 = ACCESS_FS_WRITE_FILE | ACCESS_FS_TRUNCATE;
    const CREATE_RULESET_VERSION: u32 = 1;
    const RULE_PATH_BENEATH: libc::c_int = 1;

    #[repr(C)]
    struct RulesetAttr {
        handled_access_fs: u64,
    }

    #[repr(C, packed)]
    struct PathBeneathAttr {
        allowed_access: u64,
        parent_fd: i32,
    }

    /// The write rights this kernel's ABI knows. A right from a later ABI
    /// would make the ruleset fail, so it is left out.
    pub(crate) fn handled_write_access(abi: libc::c_long) -> u64 {
        let mut rights = ACCESS_FS_WRITE_FILE
            | ACCESS_FS_REMOVE_DIR
            | ACCESS_FS_REMOVE_FILE
            | ACCESS_FS_MAKE_CHAR
            | ACCESS_FS_MAKE_DIR
            | ACCESS_FS_MAKE_REG
            | ACCESS_FS_MAKE_SOCK
            | ACCESS_FS_MAKE_FIFO
            | ACCESS_FS_MAKE_BLOCK
            | ACCESS_FS_MAKE_SYM;
        if abi >= 2 {
            rights |= ACCESS_FS_REFER;
        }
        if abi >= 3 {
            rights |= ACCESS_FS_TRUNCATE;
        }
        rights
    }

    /// The kernel's Landlock ABI version: ENOSYS without Landlock, EOPNOTSUPP
    /// when it is built but disabled at boot.
    pub(crate) fn abi() -> io::Result<libc::c_long> {
        // SAFETY: the version query reads no memory (null attr, size 0).
        let v = unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                std::ptr::null::<RulesetAttr>(),
                0usize,
                CREATE_RULESET_VERSION,
            )
        };
        if v <= 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(v)
    }

    pub(crate) fn ruleset(write_roots: &[PathBuf]) -> Result<OwnedFd, String> {
        ruleset_for(abi(), write_roots)
    }

    /// Build the ruleset for `abi` (split from [`ruleset`] so the unavailable
    /// branch is testable on a kernel that has Landlock).
    pub(crate) fn ruleset_for(
        abi: io::Result<libc::c_long>,
        write_roots: &[PathBuf],
    ) -> Result<OwnedFd, String> {
        let abi = abi.map_err(|e| unavailable(format!("Landlock: {e}")))?;
        let handled = handled_write_access(abi);
        let attr = RulesetAttr {
            handled_access_fs: handled,
        };
        // SAFETY: `attr` outlives the call and its size is passed with it.
        let fd = unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                &attr as *const RulesetAttr,
                std::mem::size_of::<RulesetAttr>(),
                0u32,
            )
        };
        if fd < 0 {
            return Err(unavailable(format!(
                "Landlock ruleset: {}",
                io::Error::last_os_error()
            )));
        }
        // SAFETY: the syscall returned a fresh close-on-exec fd we now own.
        let ruleset = unsafe { OwnedFd::from_raw_fd(fd as i32) };
        for root in write_roots {
            // A root that cannot be opened has nothing to allow beneath it;
            // skipping it only denies more.
            let Ok(file) = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_PATH)
                .open(root)
            else {
                continue;
            };
            let is_dir = file.metadata().map(|m| m.is_dir()).unwrap_or(false);
            let rule = PathBeneathAttr {
                allowed_access: if is_dir {
                    handled
                } else {
                    handled & FILE_RIGHTS
                },
                parent_fd: file.as_raw_fd(),
            };
            // SAFETY: `rule` and both fds are live for the call.
            let rc = unsafe {
                libc::syscall(
                    libc::SYS_landlock_add_rule,
                    ruleset.as_raw_fd(),
                    RULE_PATH_BENEATH,
                    &rule as *const PathBeneathAttr,
                    0u32,
                )
            };
            if rc != 0 {
                return Err(unavailable(format!(
                    "Landlock rule for {}: {}",
                    root.display(),
                    io::Error::last_os_error()
                )));
            }
        }
        Ok(ruleset)
    }

    /// Enforce `ruleset` on the calling process. Landlock requires
    /// `no_new_privs`, so setuid binaries lose their privilege in a confined
    /// exec. Async-signal-safe: raw syscalls only.
    pub(crate) fn restrict_self(ruleset: BorrowedFd) -> io::Result<()> {
        // SAFETY: plain prctl/syscall with integer arguments.
        unsafe {
            if libc::prctl(
                libc::PR_SET_NO_NEW_PRIVS,
                1 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            if libc::syscall(libc::SYS_landlock_restrict_self, ruleset.as_raw_fd(), 0u32) != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn git(dir: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    /// `main` with one commit and a linked worktree `wt`, made by git itself.
    fn linked_worktree() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("main");
        std::fs::create_dir_all(&main).unwrap();
        git(&main, &["init", "-q"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
        git(&main, &["worktree", "add", "-q", "../wt"]);
        std::fs::create_dir_all(tmp.path().join("wt/sub")).unwrap();
        let main_git = main.join(".git").canonicalize().unwrap();
        (tmp, main_git)
    }

    #[test]
    fn git_dir_of_a_linked_worktree_is_the_common_dir() {
        let (tmp, main_git) = linked_worktree();
        assert_eq!(repo_git_dir(&tmp.path().join("wt/sub")), Some(main_git));
    }

    /// `git worktree add --relative-paths` (git >= 2.48) writes both links
    /// relative: `.git` to its own dir, the back-pointer to the admin dir.
    /// Written by hand here so an older git still runs the case.
    #[test]
    fn git_dir_of_a_relative_path_worktree_is_the_common_dir() {
        let (tmp, main_git) = linked_worktree();
        std::fs::write(
            tmp.path().join("wt/.git"),
            "gitdir: ../main/.git/worktrees/wt\n",
        )
        .unwrap();
        std::fs::write(
            main_git.join("worktrees/wt/gitdir"),
            "../../../../wt/.git\n",
        )
        .unwrap();
        assert_eq!(repo_git_dir(&tmp.path().join("wt/sub")), Some(main_git));
    }

    /// A confined exec can rewrite `.git` inside its root; what it names
    /// must not become writable unless git's own records confirm it.
    #[test]
    fn a_forged_dot_git_grants_nothing() {
        let (tmp, main_git) = linked_worktree();
        let elsewhere = tmp.path().join("elsewhere");
        std::fs::create_dir_all(elsewhere.join("objects")).unwrap();
        std::fs::write(elsewhere.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        let root = tmp.path().join("r");
        std::fs::create_dir_all(&root).unwrap();
        let dot_git = root.join(".git");
        let forge = |text: String| std::fs::write(&dot_git, text).unwrap();
        let link = |target: &Path| {
            let _ = std::fs::remove_file(&dot_git);
            std::os::unix::fs::symlink(target, &dot_git).unwrap();
        };

        // A `.git` file naming an arbitrary dir.
        forge(format!("gitdir: {}\n", elsewhere.display()));
        assert_eq!(repo_git_dir(&root), None);
        // A real admin dir whose back-pointer names another worktree.
        forge(format!(
            "gitdir: {}\n",
            main_git.join("worktrees/wt").display()
        ));
        assert_eq!(repo_git_dir(&root), None);
        // Symlinks to a foreign dir or to another worktree's `.git` file.
        link(&elsewhere);
        assert_eq!(repo_git_dir(&root), None);
        link(&tmp.path().join("wt/.git"));
        assert_eq!(repo_git_dir(&root), None);

        // An admin dir forged inside the (writable) common dir, with a
        // back-pointer to this root and `commondir` naming another repo:
        // only the dir the forger already wrote in comes back.
        let fake = main_git.join("worktrees/fake");
        std::fs::create_dir_all(&fake).unwrap();
        std::fs::write(fake.join("gitdir"), format!("{}\n", dot_git.display())).unwrap();
        std::fs::write(fake.join("commondir"), format!("{}\n", elsewhere.display())).unwrap();
        std::fs::remove_file(&dot_git).unwrap();
        forge(format!("gitdir: {}\n", fake.display()));
        assert_eq!(repo_git_dir(&root), Some(main_git));

        // A pair forged wholly inside a root, so its back-pointer matches:
        // the parent of the root is not a git dir's `worktrees`, whether the
        // root merely sits in a git-looking dir or is named `worktrees`.
        let self_pointing = |root: &Path| {
            std::fs::create_dir_all(root.join("id")).unwrap();
            let dot_git = root.join(".git");
            std::fs::write(&dot_git, format!("gitdir: {}\n", root.join("id").display())).unwrap();
            std::fs::write(root.join("id/gitdir"), format!("{}\n", dot_git.display())).unwrap();
            repo_git_dir(root)
        };
        let looks_like_git = tmp.path().join("p");
        std::fs::create_dir_all(looks_like_git.join("objects")).unwrap();
        std::fs::write(looks_like_git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        assert_eq!(self_pointing(&looks_like_git.join("r")), None);
        assert_eq!(self_pointing(&tmp.path().join("q/worktrees")), None);
    }

    #[test]
    fn linked_worktrees_read_relative_entries_and_skip_forged_ones() {
        let (tmp, main_git) = linked_worktree();
        let wt = tmp.path().join("wt").canonicalize().unwrap();
        let main = tmp.path().join("main").canonicalize().unwrap();
        assert_eq!(
            repo_layout(&wt.join("sub")),
            Some((wt.clone(), main_git.clone()))
        );
        assert_eq!(repo_layout(&main), Some((main, main_git.clone())));

        std::fs::write(
            main_git.join("worktrees/wt/gitdir"),
            "../../../../wt/.git\n",
        )
        .unwrap();
        // Admin entries naming a dir without a `.git`, and one whose `.git`
        // points at another worktree's admin dir.
        let plain = tmp.path().join("plain");
        let other = tmp.path().join("other");
        std::fs::create_dir_all(&plain).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(
            other.join(".git"),
            format!("gitdir: {}\n", main_git.join("worktrees/wt").display()),
        )
        .unwrap();
        for (id, dir) in [("f1", &plain), ("f2", &other)] {
            let admin = main_git.join("worktrees").join(id);
            std::fs::create_dir_all(&admin).unwrap();
            std::fs::write(
                admin.join("gitdir"),
                format!("{}\n", dir.join(".git").display()),
            )
            .unwrap();
        }
        assert_eq!(
            linked_worktrees(&main_git),
            BTreeMap::from([(main_git.join("worktrees/wt"), wt)])
        );
    }

    #[test]
    fn git_dir_of_a_subfolder_root_is_the_enclosing_dot_git() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("r/.git")).unwrap();
        std::fs::create_dir_all(tmp.path().join("r/a")).unwrap();
        assert_eq!(
            repo_git_dir(&tmp.path().join("r/a")),
            Some(tmp.path().join("r/.git").canonicalize().unwrap())
        );
    }

    #[test]
    fn writable_roots_expand_home_and_skip_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let grant = tmp.path().join("grant");
        let home = tmp.path().join("home");
        for dir in [&root, &grant, &home.join(".cache")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let extra: Vec<String> = ["/tmp", "~/.cache", "~/.missing", "/nope-xyz-5167"]
            .map(String::from)
            .into();
        let roots = writable_roots(&root, std::slice::from_ref(&grant), &extra, Some(&home));
        for want in [
            root.clone(),
            grant.clone(),
            PathBuf::from("/tmp").canonicalize().unwrap(),
            home.join(".cache").canonicalize().unwrap(),
        ] {
            assert!(roots.contains(&want), "{want:?} missing from {roots:?}");
        }
        assert!(!roots.iter().any(|r| r.ends_with(".missing")), "{roots:?}");
        assert!(!roots.contains(&PathBuf::from("/nope-xyz-5167")));
        // No HOME: `~/` entries are dropped, not resolved against `/`.
        let roots = writable_roots(&root, &[], &extra, None);
        assert!(!roots.iter().any(|r| r.ends_with(".cache")), "{roots:?}");
    }

    /// An older kernel must get a ruleset it understands: rights from a later
    /// ABI are dropped, not sent (which would fail the ruleset).
    #[cfg(target_os = "linux")]
    #[test]
    fn handled_rights_follow_the_abi() {
        use landlock::{ACCESS_FS_REFER, ACCESS_FS_TRUNCATE, handled_write_access};
        assert_eq!(handled_write_access(1) & ACCESS_FS_REFER, 0);
        assert_eq!(handled_write_access(1) & ACCESS_FS_TRUNCATE, 0);
        assert_ne!(handled_write_access(2) & ACCESS_FS_REFER, 0);
        assert_eq!(handled_write_access(2) & ACCESS_FS_TRUNCATE, 0);
        assert_ne!(handled_write_access(3) & ACCESS_FS_TRUNCATE, 0);
        assert_eq!(handled_write_access(6), handled_write_access(3));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn unavailable_landlock_fails_closed() {
        let enosys = std::io::Error::from_raw_os_error(libc::ENOSYS);
        let err = landlock::ruleset_for(Err(enosys), &[]).expect_err("no ruleset, no exec");
        assert!(
            err.starts_with("S222: exec confinement unavailable"),
            "{err}"
        );
        assert!(err.contains("fs.exec_confinement: off"), "{err}");
    }
}
