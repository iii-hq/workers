//! Serve only the devices created by our matching private launcher: the
//! folder view over the connected data lane from FRV1, or exact files (each
//! read-only or read-write) over the mediated lanes, through the VM's own
//! client and export.
//! The helper is outside the guest PID namespace. It is this binary
//! (`__jail-view`) with the VM's backends and the vendored virtio-fs server
//! behind `iii_filesystem::fuse_dev`.
use super::{
    confine::{Serves, confine, probe},
    drain::Failure,
    frame,
    owner::Stop,
    unsupported,
};
use crate::{cli::jail_boot, sealed::exact_file, sealed::handoff::exact};
use iii_filesystem::{DynFileSystem, GrantMode, LiveViewFs, fuse_dev};
use std::{
    ffi::OsString,
    fs::File,
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{
            fs::{FileTypeExt, MetadataExt},
            net::UnixStream,
            process::CommandExt,
        },
    },
    process::{Child, Command, Stdio},
    sync::Arc,
    thread::{self, JoinHandle},
};

/// The hidden mode of this binary that serves the jail view.
pub(crate) const VIEW_MODE: &str = "__jail-view";
/// `__jail-view files <generation> <modes>`: the exact files.
const FILES: &str = "files";
/// The first device descriptor of the exact-file mode; the N devices follow.
const FIRST_DEVICE: RawFd = 3;

fn fuse_device(file: &File) -> io::Result<()> {
    let m = file.metadata()?;
    if !m.file_type().is_char_device() || m.rdev() != libc::makedev(10, 229) {
        return Err(unsupported("launcher did not supply a FUSE device"));
    }
    Ok(())
}

/// `__jail-view`: fd 0 is the issuer's connected read lane, fd 1 the FUSE
/// device that launcher A mounted. Exit 0 only when the kernel ends the
/// connection (ENODEV): `Helper::finish` reads that as the view's end.
pub(crate) fn serve_view(endpoint: OwnedFd, device: OwnedFd) -> i32 {
    // SAFETY: credential getters without arguments.
    let (uid, euid) = unsafe { (libc::getuid(), libc::geteuid()) };
    if uid != euid || uid == 0 {
        return 2;
    }
    let device = File::from(device);
    let endpoint = File::from(endpoint);
    let served = fuse_device(&device).and_then(|()| {
        if !endpoint.metadata()?.file_type().is_socket() {
            return Err(unsupported("view endpoint is not a socket"));
        }
        view(UnixStream::from(OwnedFd::from(endpoint)), &device, |fd| {
            confine(Serves::Folder(fd)).map(drop)
        })
    });
    if served.is_ok() { 0 } else { 1 }
}

fn files_args(args: &[OsString]) -> Option<([u8; 32], Vec<GrantMode>)> {
    let [mode, generation, modes] = args else {
        return None;
    };
    let generation = generation.to_str()?;
    if mode != FILES
        || generation.len() != 64
        || !generation
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return None;
    }
    let mut key = [0; 32];
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&generation[2 * i..2 * i + 2], 16).ok()?;
    }
    let modes = frame::parse_exact_modes(modes.to_str()?)?
        .into_iter()
        .map(|ro| {
            if ro {
                GrantMode::ReadOnly
            } else {
                GrantMode::ReadWrite
            }
        })
        .collect();
    Some((key, modes))
}

/// `__jail-view files <generation> <modes>`: fd 0 and fd 1 are the mediated
/// control and byte lanes, fds 3 to 3+N-1 the devices of launcher A's
/// stages in slot order, `<modes>` their N modes (`ro` or `rw`, as the
/// launcher's). The owner confirms each mode before the first request.
/// Exit 0 only when every device ended with ENODEV.
pub(crate) fn serve_files(control: OwnedFd, data: OwnedFd, args: &[OsString]) -> i32 {
    // SAFETY: credential getters without arguments.
    let (uid, euid) = unsafe { (libc::getuid(), libc::geteuid()) };
    if uid != euid || uid == 0 {
        return 2;
    }
    let Some((generation, modes)) = files_args(args) else {
        return 2;
    };
    let served = (|| {
        let lanes = [control, data].map(File::from);
        for lane in &lanes {
            if !lane.metadata()?.file_type().is_socket() {
                return Err(unsupported("exact file lane is not a socket"));
            }
        }
        let devices = (0..modes.len() as RawFd)
            .map(|i| {
                let fd = FIRST_DEVICE + i;
                // SAFETY: F_GETFD only inspects the number; an open
                // descriptor there was placed by `Helper::start_files`.
                if unsafe { libc::fcntl(fd, libc::F_GETFD) } < 0 {
                    return Err(unsupported("missing exact file device"));
                }
                // SAFETY: open, and nothing else in this fresh exec owns it.
                let device = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
                fuse_device(&device)?;
                Ok(device)
            })
            .collect::<io::Result<Vec<_>>>()?;
        let [control, data] = lanes.map(|f| UnixStream::from(OwnedFd::from(f)));
        files((control, data), generation, devices, modes, || {
            confine(Serves::Files).map(drop)
        })
    })();
    if served.is_ok() { 0 } else { 1 }
}

/// The VM's mediated client and one export per slot, served from host
/// FUSE devices on this one thread. Every export checks its slot with the
/// owner before `confine` runs and before the first kernel request.
pub(super) fn files<D: fuse_dev::Device + AsRawFd>(
    lanes: exact::Channels,
    generation: [u8; 32],
    devices: Vec<D>,
    modes: Vec<GrantMode>,
    confine: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    if modes.len() != devices.len() {
        return Err(unsupported("one exact file mode per device"));
    }
    let client = exact_file::Client::new(generation, lanes, modes)?;
    let exports = (0..devices.len())
        .map(|i| client.export(i).map(Arc::<dyn DynFileSystem>::from))
        .collect::<io::Result<Vec<_>>>()?;
    drop(client);
    // Before the filter, which denies F_SETFL: see `serve_all`.
    for device in &devices {
        nonblocking(device.as_raw_fd())?;
    }
    confine()?;
    fuse_dev::serve_all(devices.into_iter().zip(exports).collect())
}

fn nonblocking(fd: RawFd) -> io::Result<()> {
    // SAFETY: flag calls on a descriptor the caller holds.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The VM's admission and backend, served from a host FUSE device. The
/// issuer admits the view first; `confine` (`confine::confine` in the
/// process) runs before the first kernel request.
pub(super) fn view(
    endpoint: UnixStream,
    device: &impl fuse_dev::Device,
    confine: impl FnOnce(RawFd) -> io::Result<()>,
) -> io::Result<()> {
    let fd = endpoint.as_raw_fd();
    let fs = Arc::new(LiveViewFs::connect(endpoint)?);
    confine(fd)?;
    fuse_dev::serve(device, fs)
}

fn fd(ctl: &UnixStream, tag: &[u8]) -> io::Result<OwnedFd> {
    match jail_boot::recv_ctl(ctl.as_raw_fd())? {
        Some((t, Some(f))) if t == tag => Ok(f),
        _ => Err(unsupported("missing private filtered jail descriptor")),
    }
}
/// F5: `__jail-view folders <K>`: fd 1 = the folders device, fds 3..3+K =
/// the issuer endpoints in folder order. Returns the command and K watch
/// clones (a hang-up on any one stops the run).
#[allow(dead_code)] // TODO(C)
pub(super) fn folders_command(
    _device: File,
    _endpoints: Vec<UnixStream>,
) -> io::Result<(Command, Vec<UnixStream>)> {
    todo!("C: the folders helper command")
}
/// F5: `__jail-view files <gen> <modes>`: fd 0 control, fd 1 bytes, fd 3 =
/// the one files device. Returns the command and its watch clones.
#[allow(dead_code)] // TODO(A)
pub(super) fn files_command(
    _device: File,
    _view: exact::View,
) -> io::Result<(Command, Vec<UnixStream>)> {
    todo!("A: the files helper command")
}
/// F5: the folders helper's entry (`lib.rs`). fd 0 is unused.
#[allow(dead_code)] // TODO(C)
pub(crate) fn serve_folders(_zero: OwnedFd, _device: OwnedFd, _args: &[OsString]) -> i32 {
    todo!("C: serve the folders device")
}
fn monitor(child: &Child, peer: UnixStream, stop: Stop) -> io::Result<JoinHandle<()>> {
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id(), 0) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    let pid = unsafe { OwnedFd::from_raw_fd(raw as i32) };
    thread::Builder::new()
        .name("jail-view-lifeline".into())
        .spawn(move || {
            let mut fds = [
                libc::pollfd {
                    fd: pid.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: peer.as_raw_fd(),
                    events: libc::POLLRDHUP,
                    revents: 0,
                },
            ];
            loop {
                if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } >= 0
                    || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted
                {
                    break;
                }
            }
            let _ = stop.cancel(); // Failures are published directly to the owner.
        })
}
pub(super) struct Helper {
    child: Child,
    monitor: Option<JoinHandle<()>>,
}
/// The view's own stderr is /dev/null: say here, once per start, that it
/// will run without Landlock, or why it cannot start.
fn announce_confinement() -> io::Result<()> {
    use std::io::Write;
    match probe() {
        Ok(None) => Ok(()),
        Ok(Some(line)) => {
            let _ = writeln!(io::stderr(), "{line}");
            Ok(())
        }
        Err(line) => {
            let _ = writeln!(io::stderr(), "{line}");
            Err(io::Error::other(line))
        }
    }
}
impl Helper {
    pub fn start(ctl: &UnixStream, endpoint: UnixStream, stop: &Stop) -> io::Result<Self> {
        let device = File::from(fd(ctl, frame::DEVICE)?);
        fuse_device(&device)?;
        announce_confinement()?;
        let watch = endpoint.try_clone()?;
        let mut cmd = Command::new("/proc/self/exe");
        cmd.arg(VIEW_MODE)
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::from(OwnedFd::from(endpoint)))
            .stdout(device)
            .stderr(Stdio::null());
        let parent = std::process::id() as libc::pid_t;
        // No inherited directory, issuer control, launcher control or writable file.
        unsafe {
            cmd.pre_exec(move || {
                if libc::syscall(
                    libc::SYS_close_range,
                    3u32,
                    u32::MAX,
                    libc::CLOSE_RANGE_CLOEXEC,
                ) < 0
                    || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0
                    || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) < 0
                {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() != parent {
                    return Err(io::ErrorKind::BrokenPipe.into());
                }
                Ok(())
            });
        }
        Self::spawn(cmd, ctl, watch, stop)
    }
    /// One view for every exact file, each in its slot's mode: A sends one
    /// device per stage, all before it reads any stage, so none waits on
    /// this server.
    pub fn start_files(ctl: &UnixStream, view: exact::View, stop: &Stop) -> io::Result<Self> {
        let count = view.slots.len();
        if !(1..=64).contains(&count) {
            return Err(unsupported("the jail serves 1 to 64 exact files"));
        }
        let modes: Vec<_> = view.slots.iter().map(|s| s.read_only).collect();
        let devices = (0..count)
            .map(|_| {
                let device = File::from(fd(ctl, frame::DEVICE)?);
                fuse_device(&device)?;
                Ok(device)
            })
            .collect::<io::Result<Vec<_>>>()?;
        announce_confinement()?;
        let (control, data) = view.channels;
        let watch = control.try_clone()?;
        let generation: String = view.generation.iter().map(|b| format!("{b:02x}")).collect();
        let mut cmd = Command::new("/proc/self/exe");
        cmd.args([VIEW_MODE, FILES, &generation, &frame::exact_modes(&modes)])
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::from(OwnedFd::from(control)))
            .stdout(Stdio::from(OwnedFd::from(data)))
            .stderr(Stdio::null());
        let raw: Vec<RawFd> = devices.iter().map(AsRawFd::as_raw_fd).collect();
        let parent = std::process::id() as libc::pid_t;
        // The devices to fds 3.. in slot order; nothing else above stdio.
        unsafe {
            cmd.pre_exec(move || {
                // Checks first: once a device moves to 3.., it can have taken
                // the number of std's exec error pipe.
                if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0
                    || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) < 0
                {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() != parent {
                    return Err(io::ErrorKind::BrokenPipe.into());
                }
                // Copies above the range first, so no device is overwritten
                // before it moves. They and the originals are close-on-exec.
                let mut high: [RawFd; 64] = [-1; 64];
                for (i, &fd) in raw.iter().enumerate() {
                    high[i] = libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, FIRST_DEVICE + count as RawFd);
                    if high[i] < 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
                for (i, &fd) in high[..count].iter().enumerate() {
                    if libc::dup2(fd, FIRST_DEVICE + i as RawFd) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
                if libc::syscall(
                    libc::SYS_close_range,
                    (FIRST_DEVICE as usize + count) as u32,
                    u32::MAX,
                    libc::CLOSE_RANGE_CLOEXEC,
                ) < 0
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let helper = Self::spawn(cmd, ctl, watch, stop);
        drop(devices); // the view is the only holder
        helper
    }
    fn spawn(
        mut cmd: Command,
        ctl: &UnixStream,
        watch: UnixStream,
        stop: &Stop,
    ) -> io::Result<Self> {
        let mut owner = Self {
            child: cmd.spawn()?,
            monitor: None,
        };
        drop(cmd); // no extra device holder surviving an unexpected helper death
        stop.attach_pid(fd(ctl, frame::INIT_PID)?)?;
        owner.monitor = Some(monitor(&owner.child, watch, stop.clone())?);
        Ok(owner)
    }
    pub fn finish(mut self, ctl: &UnixStream) -> Result<(), Failure> {
        // A sent this only after waitpid and a non-lazy unmount that uncovered
        // the very same private underlay. Neither HUP nor a clock proves drain.
        if !matches!(jail_boot::recv_ctl(ctl.as_raw_fd()), Ok(Some((tag, None))) if tag == frame::UNMOUNTED)
        {
            return Err(Failure::Unmount);
        }
        if !self.child.wait().is_ok_and(|s| s.success()) {
            return Err(Failure::HelperWait);
        }
        self.join().map_err(|_| Failure::MonitorJoin)
    }
    fn join(&mut self) -> io::Result<()> {
        if let Some(t) = self.monitor.take() {
            t.join()
                .map_err(|_| io::Error::other("filtered jail monitor stopped"))?;
        }
        Ok(())
    }
}
impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = self.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A FUSE connection the kernel already ended.
    struct Unmounted;
    impl fuse_dev::Device for Unmounted {
        fn receive(&self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::from_raw_os_error(libc::ENODEV))
        }
        fn reply(&self, _: &[u8]) -> io::Result<usize> {
            unreachable!("no request was read")
        }
    }
    /// The same, with a descriptor of its own.
    struct Ended(File);
    impl fuse_dev::Device for Ended {
        fn receive(&self, r: &mut [u8]) -> io::Result<usize> {
            Unmounted.receive(r)
        }
        fn reply(&self, r: &[u8]) -> io::Result<usize> {
            Unmounted.reply(r)
        }
    }
    impl AsRawFd for Ended {
        fn as_raw_fd(&self) -> RawFd {
            self.0.as_raw_fd()
        }
    }
    struct Root(u64);
    impl iii_filesystem::FlatRead for Root {
        fn list(&mut self) -> io::Result<Vec<(u64, Vec<u8>)>> {
            Ok(Vec::new())
        }
        fn lookup(&mut self, _: &[u8]) -> io::Result<(u64, u64)> {
            Err(io::ErrorKind::NotFound.into())
        }
        fn size(&mut self, node: u64) -> io::Result<u64> {
            assert_eq!(node, 1);
            Ok(self.0)
        }
        fn bytes(&mut self, _: u64, _: u64, _: u32) -> io::Result<Vec<u8>> {
            Err(io::ErrorKind::NotFound.into())
        }
    }
    #[test]
    fn the_files_view_takes_a_generation_and_one_strict_mode_per_slot() {
        let generation = "0a".repeat(32);
        let args = |modes: &str| -> Vec<OsString> {
            [FILES, generation.as_str(), modes]
                .map(OsString::from)
                .to_vec()
        };
        let (key, modes) = files_args(&args("ro,rw")).unwrap();
        assert_eq!(key, [10; 32]);
        assert_eq!(modes, [GrantMode::ReadOnly, GrantMode::ReadWrite]);
        let all = vec!["rw"; 64].join(",");
        assert_eq!(
            files_args(&args(&all)).unwrap().1,
            vec![GrantMode::ReadWrite; 64]
        );
        let many = vec!["ro"; 65].join(",");
        for modes in ["", "1", "2", "ro,", "ro,,rw", "RO", "wo", many.as_str()] {
            assert!(files_args(&args(modes)).is_none(), "{modes:?}");
        }
        let upper = "0A".repeat(32);
        for bad in [
            vec![FILES, upper.as_str(), "ro"],
            vec![FILES, &generation[2..], "ro"],
            vec!["view", generation.as_str(), "ro"],
            vec![FILES, generation.as_str()],
            vec![FILES, generation.as_str(), "ro", "rw"],
        ] {
            let bad: Vec<OsString> = bad.into_iter().map(OsString::from).collect();
            assert!(files_args(&bad).is_none(), "{bad:?}");
        }
    }
    /// The owner is the authority for each slot's mode: a view that claims
    /// read-write for a read-only grant, or a mode count that is not the
    /// device count, never reaches the confinement or a kernel request.
    #[test]
    fn a_files_view_with_a_wrong_mode_does_not_start() {
        use crate::sealed::exact_file::Owner;
        const G: [u8; 32] = [9; 32];
        use GrantMode::{ReadOnly, ReadWrite};
        // (owner's mode, view's modes, devices, the owner refuses with EACCES)
        for (granted, modes, devices, owner_refused) in [
            (ReadOnly, vec![ReadWrite], 1, true),
            (ReadWrite, vec![ReadOnly], 1, true),
            (ReadOnly, vec![ReadOnly], 2, false),
            (ReadOnly, vec![ReadOnly; 2], 1, false),
        ] {
            let file = tempfile::tempfile().unwrap();
            let (owner, lanes) = Owner::new(G, vec![(file, granted)]).unwrap();
            let devices = (0..devices)
                .map(|_| Ended(tempfile::tempfile().unwrap()))
                .collect();
            let started = files(lanes, G, devices, modes.clone(), || {
                panic!("confined with {modes:?}")
            });
            let error = started.expect_err("a wrong mode started");
            assert_eq!(
                error.raw_os_error() == Some(libc::EACCES),
                owner_refused,
                "{granted:?} {modes:?}: {error}"
            );
            drop(owner);
        }
    }
    /// The kernel protocol itself is tested in `iii_filesystem::fuse_dev`.
    #[test]
    fn view_admits_like_the_vm_and_ends_cleanly_only_on_enodev() {
        use iii_filesystem::serve_flat_read;
        use std::io::Write;
        let (host, peer) = UnixStream::pair().unwrap();
        let issuer = thread::spawn(move || serve_flat_read(host, Root(0)));
        view(peer, &Unmounted, |_| Ok(())).unwrap();
        issuer.join().unwrap().unwrap();
        // A root with content, a closed service or a queued stale reply is refused.
        let (host, peer) = UnixStream::pair().unwrap();
        let issuer = thread::spawn(move || serve_flat_read(host, Root(1)));
        assert!(view(peer, &Unmounted, |_| Ok(())).is_err());
        issuer.join().unwrap().unwrap();
        let (host, peer) = UnixStream::pair().unwrap();
        drop(host);
        assert!(view(peer, &Unmounted, |_| Ok(())).is_err());
        let (mut host, peer) = UnixStream::pair().unwrap();
        host.write_all(b"stale").unwrap();
        assert!(view(peer, &Unmounted, |_| Ok(())).is_err());
    }
    #[test]
    fn view_mode_refuses_a_device_that_is_not_fuse() {
        let (endpoint, _issuer) = UnixStream::pair().unwrap();
        let (device, _other) = UnixStream::pair().unwrap();
        // SAFETY: credential getters without arguments.
        let (uid, euid) = unsafe { (libc::getuid(), libc::geteuid()) };
        // Credentials are refused first (2); the device check follows (1).
        let expected = if uid != euid || uid == 0 { 2 } else { 1 };
        assert_eq!(serve_view(endpoint.into(), device.into()), expected);
    }
    #[test]
    fn clean_helper_exit_without_exact_unmount_message_is_not_a_drain() {
        use std::io::Write;
        let (ctl, peer) = jail_boot::seqpacket_pair().unwrap();
        let mut peer = UnixStream::from(peer);
        peer.write_all(b"ready").unwrap();
        drop(peer);
        let owner = Helper {
            child: Command::new("/bin/true").spawn().unwrap(),
            monitor: None,
        };
        assert!(owner.finish(&UnixStream::from(ctl)).is_err());
    }
    #[test]
    fn idle_endpoint_loss_stops_only_attached_inert_child() {
        let (host, read) = UnixStream::pair().unwrap();
        let mut jail = Command::new("/bin/sleep").arg("10").spawn().unwrap();
        let mut helper = Command::new("/bin/sleep").arg("10").spawn().unwrap();
        let stop = Stop::default();
        stop.attach(&jail).unwrap();
        let watch = monitor(&helper, read, stop).unwrap();
        drop(host);
        watch.join().unwrap();
        assert!(!jail.wait().unwrap().success());
        assert!(helper.try_wait().unwrap().is_none());
        helper.kill().unwrap();
        helper.wait().unwrap();
    }

    #[test]
    fn cancelled_owner_still_requires_exact_launcher_message_and_helper_reap() {
        use super::super::{
            drain::{FilteredDrain, Pending},
            owner::{Guard, Owner},
        };
        use std::{io::Write, os::unix::fs::PermissionsExt};
        for (message, exe, expected) in [
            (frame::UNMOUNTED, "/bin/true", Ok(())),
            (
                &b"ready"[..],
                "/bin/true",
                Err("sealed-stop/filtered-unmount"),
            ),
            (
                frame::UNMOUNTED,
                "/bin/false",
                Err("sealed-stop/filtered-helper-wait"),
            ),
        ] {
            let dir = tempfile::Builder::new()
                .permissions(std::fs::Permissions::from_mode(0o700))
                .tempdir()
                .unwrap();
            let run = crate::wire::SealRun {
                vm_id: "idle".into(),
                instance: 1.try_into().unwrap(),
                seal_id: "a".repeat(32).try_into().unwrap(),
            };
            let witness = FilteredDrain::arm(dir.path(), &run).unwrap();
            let pending = Pending::take(&File::open(dir.path()).unwrap(), &run).unwrap();
            let mut init = Command::new("/bin/sleep").arg("10").spawn().unwrap();
            let stop = Stop::default();
            stop.attach(&init).unwrap();
            let (sender, done) = tokio::sync::oneshot::channel();
            let owner = Owner {
                guard: Guard(stop),
                gate: None,
                done,
            };
            let (ctl, peer) = jail_boot::seqpacket_pair().unwrap();
            let helper = Helper {
                child: Command::new(exe).spawn().unwrap(),
                monitor: None,
            };
            let waiter = thread::spawn(move || {
                let result = pending.finish(helper.finish(&UnixStream::from(ctl)));
                // Lifeline cancellation drops the receiver. Proof must not depend on delivery.
                assert!(sender.send(result).is_err());
            });
            drop(owner);
            use std::os::unix::process::ExitStatusExt;
            assert_eq!(init.wait().unwrap().signal(), Some(libc::SIGKILL));
            assert!(witness.confirm().is_err());
            UnixStream::from(peer).write_all(message).unwrap();
            waiter.join().unwrap();
            assert_eq!(witness.confirm(), expected);
        }
    }
}
