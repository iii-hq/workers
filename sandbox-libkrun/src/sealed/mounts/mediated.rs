//! Linux trusted-host profile. The provisioner (not the requester) creates a fresh
//! 0700 project directly under the system sticky tmpfs /dev/shm and retains its FD.
//! Only direct, host-created leaves are eligible: regular files of the service UID
//! with owner rw and one link, without exec, set-ID, sticky or o+w bits (group rw is
//! allowed, Rev 3.6e: the 0700 placement keeps the group out). The service UID, root, mount
//! namespace administrator and state allocator are trusted: they do not delegate
//! these FDs, introduce bind views, create links outside the placement, put state
//! on this tmpfs, or migrate state there during the generation. All provisioner
//! operations that repurpose the placement must take its exclusive flock. Renaming
//! ordinary leaves within the placement needs no re-enrollment. The lock coordinates
//! cooperating host processes, not an adversarial same-UID peer. Without these
//! authorities pass None, never derive the provisioner receipt from the request.
//!
//! Rev 3.4, the managed route: with no provisioned placement, each exact file is
//! admitted by the host folder rules instead (`EligibleFiles::host`).
use super::*;

#[cfg(target_os = "linux")]
/// The longest wait for a busy placement lock.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

#[cfg(target_os = "linux")]
/// Retries a busy (EWOULDBLOCK) flock for `LOCK_WAIT`: the manager's fork window, a child holds the lock until its exec.
/// Async, so the wait never stops the manager's single runtime thread.
async fn lock(placement: &File) -> bool {
    use std::time::{Duration, Instant};
    let end = Instant::now() + LOCK_WAIT;
    let mut pause = Duration::from_millis(10);
    loop {
        // SAFETY: flock on a live descriptor.
        if unsafe { libc::flock(placement.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return true;
        }
        let busy = std::io::Error::last_os_error().raw_os_error() == Some(libc::EWOULDBLOCK);
        let left = end.saturating_duration_since(Instant::now());
        if !busy || left.is_zero() {
            return false;
        }
        tokio::time::sleep(pause.min(left)).await;
        pause = (pause * 2).min(Duration::from_millis(50));
    }
}

/// Move the entire result into the registered generation owner until I/O drain.
/// Do not pass it or any duplicate to a child. No project or state FD accessor.
pub(crate) struct EligibleFiles {
    pins: PinnedMountSet,
    /// The locked placement and its label; `None` for host-admitted files.
    placement: Option<(File, PathBuf)>,
    /// The identity chains a writable folder must not hold: the placement's,
    /// or each host file's parent and every directory above it.
    chains: Vec<Vec<ObjectIdentity>>,
}

pub(crate) use super::HostFile;

#[cfg(target_os = "linux")]
fn tmpfs(fd: &File) -> bool {
    let mut buf = std::mem::MaybeUninit::uninit();
    // SAFETY: live descriptor and writable statfs output, read only on success.
    unsafe {
        libc::fstatfs(fd.as_raw_fd(), buf.as_mut_ptr()) == 0
            && buf.assume_init().f_type == libc::TMPFS_MAGIC
    }
}

#[cfg(target_os = "linux")]
/// Rev 3.6e: a pin in the placement may have group rw (a umask 002 user's
/// file); the 0700 placement keeps the group out. It is a regular file of
/// this euid with owner rw and one link, without exec, set-ID, sticky or o+w
/// bits.
fn placement_pin(m: &std::fs::Metadata, uid: u32) -> bool {
    let mode = m.mode() & 0o7777;
    m.file_type().is_file()
        && m.uid() == uid
        && m.nlink() == 1
        && mode & 0o600 == 0o600
        && mode & 0o7113 == 0
}

#[cfg(target_os = "linux")]
fn view(fd: &File) -> Result<u64> {
    let mut buf = std::mem::MaybeUninit::uninit();
    // SAFETY: empty path selects the live fd; read initialized output only on success.
    if unsafe {
        libc::statx(
            fd.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            libc::STATX_MNT_ID,
            buf.as_mut_ptr(),
        )
    } == 0
    {
        let st = unsafe { buf.assume_init() };
        if st.stx_mask & libc::STATX_MNT_ID != 0 {
            return Ok(st.stx_mnt_id);
        }
    }
    Err(MountError::IneligiblePlacement)
}

impl EligibleFiles {
    pub(crate) fn pins(&self) -> &PinnedMountSet {
        &self.pins
    }

    /// Linux only: the private tmpfs placement (R8: macOS has the managed
    /// route alone).
    #[cfg(target_os = "linux")]
    /// `manager` is mandatory; `other` includes every other configured state root.
    /// The independently retained project directory is privileged host input only.
    pub(crate) async fn admit(
        root: &ProjectMountRoot,
        provisioned: Option<&File>,
        mounts: &[SealMount],
        authority: MountAuthority,
        manager: &File,
        other: &[File],
    ) -> Result<Self> {
        let bad = MountError::IneligiblePlacement;
        let grants = BootFileGrants::check(mounts, authority)?;
        let receipt = provisioned.ok_or(bad)?;
        if mounts.is_empty()
            || root.label.parent() != Some(Path::new("/dev/shm"))
            || identity(receipt)? != identity(&root.dir)?
            || view(receipt)? != view(&root.dir)?
        {
            return Err(bad);
        }
        let parent = ProjectMountRoot::open(Path::new("/dev/shm"))?;
        let pm = parent.dir.metadata().map_err(|_| bad)?;
        let meta = receipt.metadata().map_err(|_| bad)?;
        let uid = unsafe { libc::geteuid() };
        if !tmpfs(receipt)
            || pm.uid() != 0
            || pm.mode() & 0o1777 != 0o1777
            || view(&parent.dir)? != view(receipt)?
            || meta.uid() != uid
            || meta.mode() & 0o7777 != 0o700
        {
            return Err(bad);
        }
        // Independent open description so a failed admission never unlocks another owner.
        let placement =
            open_relative(receipt, Path::new("."), dir_flags(), true).map_err(|_| bad)?;
        if !lock(&placement).await {
            return Err(bad);
        }
        let mut states = Vec::new();
        for state in std::iter::once(manager).chain(other) {
            if identity(state)?.0 == meta.dev() {
                return Err(bad);
            }
            require_disjoint(receipt, state)?;
            states.push(state.try_clone().map_err(|_| bad)?);
        }
        if !matches!(
            fstatat(receipt, ".iii", AtFlags::AT_SYMLINK_NOFOLLOW),
            Err(Errno::ENOENT)
        ) {
            return Err(bad);
        }
        if mounts
            .iter()
            .any(|m| Path::new(&m.host_path).parent() != Some(root.label.as_path()))
        {
            return Err(bad);
        }
        let pins = grants.pin_private(root, &states)?;
        for pin in pins.mounts() {
            let m = pin.file.metadata().map_err(|_| bad)?;
            if !placement_pin(&m, uid) || view(&pin.file)? != view(receipt)? {
                return Err(bad);
            }
        }
        let mut chain = Vec::new();
        walk_up(receipt, |id| {
            chain.push(id);
            Ok(true)
        })
        .map_err(|_| bad)?;
        Ok(Self {
            pins,
            placement: Some((placement, root.label.clone())),
            chains: vec![chain],
        })
    }

    /// Rev 3.4: `files` were admitted, in `mounts` order, by the host folder
    /// rules (walk, roots, reserved state, `nlink == 1`, file system). The
    /// declarations pass the same checks as the placement's files.
    pub(crate) fn host(
        mounts: &[SealMount],
        authority: MountAuthority,
        files: Vec<HostFile>,
    ) -> Result<Self> {
        validate_private(mounts, authority)?;
        if mounts.is_empty()
            || files.len() != mounts.len()
            || mounts.iter().any(|m| m.kind != SealMountKind::File)
        {
            return Err(MountError::WrongKind);
        }
        let (pins, chains) = mounts
            .iter()
            .zip(files)
            .map(|(m, f)| {
                let pin = PinnedMount {
                    file: f.pin,
                    identity: f.identity,
                    kind: SealMountKind::File,
                    mode: if m.read_only {
                        GrantMode::ReadOnly
                    } else {
                        GrantMode::ReadWrite
                    },
                    guest_path: m.guest_path.clone(),
                };
                (pin, f.chain)
            })
            .unzip();
        Ok(Self {
            pins: PinnedMountSet {
                mounts: pins,
                state: ReservedState::default(),
            },
            placement: None,
            chains,
        })
    }

    /// Admitted by the host folder rules, with no placement.
    pub(crate) fn is_host(&self) -> bool {
        self.placement.is_none()
    }

    /// The placement folder the files are directly in.
    #[cfg(target_os = "linux")]
    pub(crate) fn placement_dir(&self) -> Option<&Path> {
        self.placement.as_ref().map(|(_, label)| label.as_path())
    }

    /// The chains a writable folder must not hold (`check_exact_overlap`).
    pub(crate) fn chains(&self) -> &[Vec<ObjectIdentity>] {
        &self.chains
    }

    /// Slots are declaration-order indices. Borrow only from the generation owner.
    pub(crate) fn slots(&self) -> impl Iterator<Item = (usize, GrantMode, &File)> {
        self.pins
            .mounts()
            .iter()
            .enumerate()
            .map(|(i, p)| (i, p.mode, &p.file))
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) mod tests {
    use super::*;
    use std::os::unix::fs::{FileExt, OpenOptionsExt, PermissionsExt};

    /// Runs `f` on a current-thread runtime, as the private manager does.
    pub(crate) fn block<T>(f: impl std::future::Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(f)
    }

    #[test]
    fn private_tmpfs_exact_generation() {
        let project = tempfile::tempdir_in("/dev/shm").unwrap();
        std::fs::set_permissions(project.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let receipt = File::open(project.path()).unwrap();
        let root = ProjectMountRoot::open(project.path()).unwrap();
        let state = tempfile::tempdir_in("/tmp").unwrap();
        let state = File::open(state.path()).unwrap();
        let mut mounts = Vec::new();
        for (name, ro) in [("a", true), ("b", false)] {
            let path = project.path().join(name);
            File::options()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&path)
                .unwrap()
                .write_at(b"old", 0)
                .unwrap();
            mounts.push(SealMount {
                host_path: path.to_str().unwrap().into(),
                guest_path: format!("/{name}"),
                kind: SealMountKind::File,
                read_only: ro,
            });
        }
        let admit = |receipt, authority, state: &File| {
            block(EligibleFiles::admit(
                &root,
                receipt,
                &mounts,
                authority,
                state,
                &[],
            ))
        };
        assert!(admit(None, MountAuthority::Project, &state).is_err());
        assert!(admit(Some(&receipt), MountAuthority::Scoped, &state).is_err());
        assert!(admit(Some(&receipt), MountAuthority::Project, &receipt).is_err());
        let owner = admit(Some(&receipt), MountAuthority::Project, &state).unwrap();
        assert!(admit(Some(&receipt), MountAuthority::Project, &state).is_err());
        let path = project.path().join("b");
        let moved = project.path().join("moved");
        std::fs::rename(&path, &moved).unwrap();
        std::fs::write(&path, b"new").unwrap();
        let slots: Vec<_> = owner.slots().collect();
        assert_eq!(slots.len(), 2);
        assert!(slots[0].2.write_at(b"x", 0).is_err());
        assert_eq!(slots[1].2.write_at(b"X", 0).unwrap(), 1);
        assert_eq!(std::fs::read(moved).unwrap(), b"Xld");
        assert_eq!(std::fs::read(path).unwrap(), b"new");
    }

    /// Runs `name` alone in a fresh test process: it forks, or holds a lock
    /// for seconds. True in that process.
    fn alone(name: &str) -> bool {
        const CASE: &str = "PRIVATE_PLACEMENT_CASE";
        if std::env::var(CASE).as_deref() == Ok(name) {
            return true;
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .env(CASE, name)
            .args([
                "--exact",
                &format!("{}::{name}", module_path!().split_once("::").unwrap().1),
                "--test-threads=1",
                "--nocapture",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        false
    }

    /// A placement with one writable file, the state on another device, and
    /// an open description of the placement that holds its lock.
    fn held_placement() -> (tempfile::TempDir, tempfile::TempDir, Vec<SealMount>, File) {
        let (project, state, mounts) = placement(0o600);
        let held = File::open(project.path()).unwrap();
        // SAFETY: flock on a live descriptor.
        assert_eq!(unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX) }, 0);
        (project, state, mounts, held)
    }

    /// A 0700 placement with one writable file `b` of `mode`, and the state on
    /// another device.
    fn placement(mode: u32) -> (tempfile::TempDir, tempfile::TempDir, Vec<SealMount>) {
        let project = tempfile::tempdir_in("/dev/shm").unwrap();
        std::fs::set_permissions(project.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = project.path().join("b");
        File::options()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
            .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        let mounts = vec![SealMount {
            host_path: path.to_str().unwrap().into(),
            guest_path: "/b".into(),
            kind: SealMountKind::File,
            read_only: false,
        }];
        (project, tempfile::tempdir_in("/tmp").unwrap(), mounts)
    }

    /// Rev 3.6e: a pin may have group rw, as a umask 002 user makes it (the
    /// R7 `mixed` lane's 0660 B). o+w, exec, set-ID or sticky bits and a
    /// second link are refused.
    #[test]
    fn a_placement_pin_may_have_group_rw_but_not_o_w() {
        for (mode, admitted) in [
            (0o600, true),
            (0o660, true),
            (0o664, true),
            (0o606, false),
            (0o602, false),
            (0o662, false),
            (0o4660, false),
            (0o2660, false),
            (0o1660, false),
            (0o760, false),
            (0o670, false),
            (0o661, false),
        ] {
            let (project, state, mounts) = placement(mode);
            let got = block(admit_held(&project, &state, &mounts));
            if admitted {
                assert!(got.is_ok(), "{mode:o}: {:?}", got.err());
            } else {
                assert!(
                    matches!(got.as_ref().err(), Some(MountError::IneligiblePlacement)),
                    "{mode:o}: {:?}",
                    got.as_ref().err()
                );
            }
        }
        let (project, state, mounts) = placement(0o660);
        std::fs::hard_link(project.path().join("b"), project.path().join("b2")).unwrap();
        let got = block(admit_held(&project, &state, &mounts));
        assert!(
            matches!(got.as_ref().err(), Some(MountError::Reserved)),
            "{:?}",
            got.err()
        );
        // The pin step refuses a second link first; the rule holds on its own.
        let uid = unsafe { libc::geteuid() };
        let b = std::fs::metadata(project.path().join("b")).unwrap();
        assert!(!placement_pin(&b, uid), "two links");
        std::fs::remove_file(project.path().join("b2")).unwrap();
        let b = std::fs::metadata(project.path().join("b")).unwrap();
        assert!(placement_pin(&b, uid));
        assert!(!placement_pin(&b, uid.wrapping_add(1)), "another owner");
        assert!(
            !placement_pin(&project.path().metadata().unwrap(), uid),
            "a folder"
        );
    }

    async fn admit_held(
        project: &tempfile::TempDir,
        state: &tempfile::TempDir,
        mounts: &[SealMount],
    ) -> Result<EligibleFiles> {
        EligibleFiles::admit(
            &ProjectMountRoot::open(project.path()).unwrap(),
            Some(&File::open(project.path()).unwrap()),
            mounts,
            MountAuthority::Project,
            &File::open(state.path()).unwrap(),
            &[],
        )
        .await
    }

    /// The fork window: a forked child keeps a copy of the lock's open
    /// description for 300 ms, then exits. The admit waits and succeeds.
    #[test]
    fn a_lock_held_by_a_forked_child_is_waited_for() {
        if !alone("a_lock_held_by_a_forked_child_is_waited_for") {
            return;
        }
        let (project, state, mounts, held) = held_placement();
        // Before the fork: the child holds the lock for 300 ms after it.
        let start = std::time::Instant::now();
        // SAFETY: one test thread; the child only sleeps and exits.
        let child = unsafe { libc::fork() };
        if child == 0 {
            unsafe {
                libc::usleep(300_000);
                libc::_exit(0);
            }
        }
        assert!(child > 0);
        drop(held);
        let admitted = block(admit_held(&project, &state, &mounts));
        let took = start.elapsed();
        let mut status = 0;
        // SAFETY: our own child.
        unsafe { libc::waitpid(child, &mut status, 0) };
        assert!(admitted.is_ok(), "{:?}", admitted.err());
        assert!(took >= std::time::Duration::from_millis(300), "{took:?}");
    }

    /// A live run holds the lock: the same refusal, after about `LOCK_WAIT`.
    /// The wait leaves the runtime's one thread free: a task beside it runs.
    #[test]
    fn a_held_lock_refuses_after_the_wait() {
        if !alone("a_held_lock_refuses_after_the_wait") {
            return;
        }
        let (project, state, mounts, held) = held_placement();
        let start = std::time::Instant::now();
        let (refused, ticks) = block(async {
            tokio::join!(admit_held(&project, &state, &mounts), async {
                let mut ticks = 0;
                while start.elapsed() < std::time::Duration::from_millis(1500) {
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    ticks += 1;
                }
                ticks
            })
        });
        let refused = refused.err();
        let took = start.elapsed();
        assert!(ticks >= 5, "{ticks} ticks beside the wait");
        assert!(
            matches!(refused, Some(MountError::IneligiblePlacement)),
            "{refused:?}"
        );
        assert!(
            took >= std::time::Duration::from_millis(1900)
                && took <= std::time::Duration::from_secs(3),
            "{took:?}"
        );
        drop(held);
    }
}
