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
/// The files device's descriptor in the files helper.
const FILES_DEVICE: RawFd = 3;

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
/// control and byte lanes, fd 3 the device of launcher A's one files stage,
/// `<modes>` the N modes of its entries (`ro` or `rw`, as the launcher's).
/// The owner confirms every slot before the first request. Exit 0 only when
/// the device ended with ENODEV.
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
        // SAFETY: F_GETFD only inspects the number; an open descriptor
        // there was placed by `files_command`.
        if unsafe { libc::fcntl(FILES_DEVICE, libc::F_GETFD) } < 0 {
            return Err(unsupported("missing exact files device"));
        }
        // SAFETY: open, and nothing else in this fresh exec owns it.
        let device = File::from(unsafe { OwnedFd::from_raw_fd(FILES_DEVICE) });
        fuse_device(&device)?;
        let [control, data] = lanes.map(|f| UnixStream::from(OwnedFd::from(f)));
        files((control, data), generation, &device, modes, || {
            confine(Serves::Files).map(drop)
        })
    })();
    if served.is_ok() { 0 } else { 1 }
}

/// The VM's mediated client and its one export of every slot, served from
/// the host FUSE device of the files stage. The export confirms every slot
/// with the owner before `confine` runs and before the first kernel request.
pub(super) fn files(
    lanes: exact::Channels,
    generation: [u8; 32],
    device: &impl fuse_dev::Device,
    modes: Vec<GrantMode>,
    confine: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let client = exact_file::Client::new(generation, lanes, modes)?;
    let export = Arc::<dyn DynFileSystem>::from(client.export_set()?);
    drop(client);
    confine()?;
    fuse_dev::serve(device, export)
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
/// the one files device; nothing else above stdio. Returns the command and
/// its watch: a clone of the control lane.
pub(super) fn files_command(
    device: File,
    view: exact::View,
) -> io::Result<(Command, Vec<UnixStream>)> {
    files_command_at("/proc/self/exe", device, view)
}
fn files_command_at(
    exe: &str,
    device: File,
    view: exact::View,
) -> io::Result<(Command, Vec<UnixStream>)> {
    use iii_supervisor::sealed_gate::MAX_EXACT_FILES;
    if !(1..=MAX_EXACT_FILES).contains(&view.slots.len()) {
        return Err(unsupported("the jail serves 1 to 1024 exact files"));
    }
    let modes: Vec<_> = view.slots.iter().map(|s| s.read_only).collect();
    let (control, data) = view.channels;
    let watch = control.try_clone()?;
    let generation: String = view.generation.iter().map(|b| format!("{b:02x}")).collect();
    let mut cmd = Command::new(exe);
    cmd.args([VIEW_MODE, FILES, &generation, &frame::exact_modes(&modes)])
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::from(OwnedFd::from(control)))
        .stdout(Stdio::from(OwnedFd::from(data)))
        .stderr(Stdio::null());
    let parent = std::process::id() as libc::pid_t;
    // SAFETY: async-signal-safe calls only, between fork and exec. The hook
    // owns `device`: the command holds it until it is dropped after spawn,
    // and the helper is then its only holder.
    unsafe {
        cmd.pre_exec(move || {
            let raw = device.as_raw_fd();
            // Checks first: once the device moves to 3, it can have taken
            // the number of std's exec error pipe.
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0
                || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) < 0
            {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            // A copy above 3 first, so dup2 always makes a new, inheritable
            // fd 3 (the original can be 3, and is close-on-exec).
            let high = libc::fcntl(raw, libc::F_DUPFD_CLOEXEC, FILES_DEVICE + 1);
            if high < 0
                || libc::dup2(high, FILES_DEVICE) < 0
                || libc::syscall(
                    libc::SYS_close_range,
                    (FILES_DEVICE + 1) as u32,
                    u32::MAX,
                    libc::CLOSE_RANGE_CLOEXEC,
                ) < 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok((cmd, vec![watch]))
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
    // Remove at integration: B's `Helpers::start` receives the devices,
    // spawns `files_command` and attaches INIT_PID once.
    pub fn start_files(ctl: &UnixStream, view: exact::View, stop: &Stop) -> io::Result<Self> {
        let device = File::from(fd(ctl, frame::DEVICE)?);
        fuse_device(&device)?;
        announce_confinement()?;
        let (cmd, mut watches) = files_command(device, view)?;
        Self::spawn(cmd, ctl, watches.remove(0), stop)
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
        let all = vec!["rw"; 1024].join(",");
        assert_eq!(
            files_args(&args(&all)).unwrap().1,
            vec![GrantMode::ReadWrite; 1024]
        );
        let many = vec!["ro"; 1025].join(",");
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
    /// read-write for a read-only grant, or more slots than the owner has,
    /// never reaches the confinement or a kernel request.
    #[test]
    fn a_files_view_with_a_wrong_mode_does_not_start() {
        use crate::sealed::exact_file::Owner;
        const G: [u8; 32] = [9; 32];
        use GrantMode::{ReadOnly, ReadWrite};
        // (owner's modes, view's modes, the owner refuses with EACCES)
        for (granted, modes, owner_refused) in [
            (vec![ReadOnly], vec![ReadWrite], true),
            (vec![ReadWrite], vec![ReadOnly], true),
            (vec![ReadOnly; 2], vec![ReadOnly, ReadWrite], true),
            (vec![ReadOnly], vec![ReadOnly; 2], false),
        ] {
            let slots = granted
                .iter()
                .map(|&mode| (tempfile::tempfile().unwrap(), mode))
                .collect();
            let (owner, lanes) = Owner::new(G, slots).unwrap();
            let device = Ended(tempfile::tempfile().unwrap());
            let started = files(lanes, G, &device, modes.clone(), || {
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
    /// The helper command: the lanes at fds 0 and 1, the one device at fd 3,
    /// nothing else above stdio, no new privileges; the watch is a clone of
    /// the control lane. A script that execs `sleep` stands in for the
    /// helper, so its descriptors are only what the command gave it.
    #[test]
    fn the_files_command_places_the_one_device_at_fd_3() {
        use crate::sealed::boot_plan::ExactSlot;
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("helper");
        std::fs::write(&exe, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let (control, _control_peer) = UnixStream::pair().unwrap();
        let (data, _data_peer) = UnixStream::pair().unwrap();
        let identity = |m: std::fs::Metadata| (m.dev(), m.ino());
        let of = |fd: RawFd| identity(std::fs::metadata(format!("/proc/self/fd/{fd}")).unwrap());
        let lanes = [&control, &data].map(|l| of(l.as_raw_fd()));
        let slots = [true, false, true]
            .map(|read_only| ExactSlot {
                guest_path: String::new(),
                read_only,
            })
            .to_vec();
        let view = exact::View {
            slots,
            generation: [7; 32],
            channels: (control, data),
        };
        let device = tempfile::tempfile().unwrap();
        let expected = identity(device.metadata().unwrap());
        let (mut cmd, watches) = files_command_at(exe.to_str().unwrap(), device, view).unwrap();
        let [watch] = &watches[..] else {
            panic!("one watch")
        };
        assert_eq!(of(watch.as_raw_fd()), lanes[0]);
        let args: Vec<_> = cmd.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args, [VIEW_MODE, FILES, &"07".repeat(32), "ro,rw,ro"]);
        let mut child = cmd.spawn().unwrap();
        drop(cmd); // the helper is the device's only holder
        let proc = std::path::Path::new("/proc").join(child.id().to_string());
        // Until sleep runs: exec names the process before it closes the
        // close-on-exec descriptors (the script's own among them).
        let mut seen = None;
        for _ in 0..500 {
            let state = std::fs::read_to_string(proc.join("stat")).unwrap_or_default();
            let comm = std::fs::read_to_string(proc.join("comm")).unwrap_or_default();
            if comm.trim() == "sleep" && state.contains(") S ") {
                let mut open: Vec<u32> = std::fs::read_dir(proc.join("fd"))
                    .unwrap()
                    .map(|e| e.unwrap().file_name().to_str().unwrap().parse().unwrap())
                    .collect();
                open.sort_unstable();
                let at =
                    |fd: u32| identity(std::fs::metadata(proc.join(format!("fd/{fd}"))).unwrap());
                let status = std::fs::read_to_string(proc.join("status")).unwrap();
                seen = Some((open, [at(0), at(1), at(3)], status));
                break;
            }
            thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = child.kill();
        child.wait().unwrap();
        let (open, placed, status) = seen.expect("the helper ran");
        assert_eq!(open, [0, 1, 2, 3]);
        assert_eq!(placed, [lanes[0], lanes[1], expected]);
        assert!(status.contains("NoNewPrivs:\t1"), "{status}");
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
