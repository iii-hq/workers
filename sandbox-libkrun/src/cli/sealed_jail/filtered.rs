//! Serve only the devices created by our matching private launcher: every
//! folder over the folder proxy's one TreeFs stream (FRV3), or exact files
//! (each read-only or read-write) over the mediated lanes, through the VM's
//! own clients and exports.
//! The helper is outside the guest PID namespace. It is this binary
//! (`__jail-view`) with the VM's backends and the vendored virtio-fs server
//! behind `iii_filesystem::fuse_dev`.
use super::{
    confine::{Serves, confine, filter, probe, restrict},
    drain::Failure,
    frame,
    owner::Stop,
    unsupported,
};
use crate::{cli::jail_boot, sealed::exact_file, sealed::handoff::exact};
use iii_filesystem::{DynFileSystem, TreeViewFs, fuse_dev};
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
/// `__jail-view files <generation> <count>`: the exact files.
const FILES: &str = "files";
/// The files device's descriptor in the files helper.
const FILES_DEVICE: RawFd = 3;
/// `__jail-view folders`: every folder, from the folder proxy's stream.
const FOLDERS: &str = "folders";
/// The folder proxy's stream in the folders helper (fd 1 is the device).
pub(super) const FOLDERS_STREAM: RawFd = 3;

fn fuse_device(file: &File) -> io::Result<()> {
    let m = file.metadata()?;
    if !m.file_type().is_char_device() || m.rdev() != libc::makedev(10, 229) {
        return Err(unsupported("launcher did not supply a FUSE device"));
    }
    Ok(())
}

fn files_args(args: &[OsString]) -> Option<([u8; 32], usize)> {
    let [mode, generation, count] = args else {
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
    let text = count.to_str()?;
    let count = text
        .parse::<usize>()
        .ok()
        .filter(|&n| n >= 1 && n.to_string() == text)?;
    Some((key, count))
}

/// `__jail-view files <generation> <count>`: fd 0 and fd 1 are the mediated
/// control and byte lanes, fd 3 the device of launcher A's one files stage.
/// Every entry's mode comes from the owner's first frame on fd 0, and the
/// owner confirms every slot before the first request. Exit 0 only when the
/// device ended with ENODEV.
pub(crate) fn serve_files(control: OwnedFd, data: OwnedFd, args: &[OsString]) -> i32 {
    // SAFETY: credential getters without arguments.
    let (uid, euid) = unsafe { (libc::getuid(), libc::geteuid()) };
    if uid != euid || uid == 0 {
        return 2;
    }
    let Some((generation, count)) = files_args(args) else {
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
        // there was placed by `files_command_at`.
        if unsafe { libc::fcntl(FILES_DEVICE, libc::F_GETFD) } < 0 {
            return Err(unsupported("missing exact files device"));
        }
        // SAFETY: open, and nothing else in this fresh exec owns it.
        let device = File::from(unsafe { OwnedFd::from_raw_fd(FILES_DEVICE) });
        fuse_device(&device)?;
        let [control, data] = lanes.map(|f| UnixStream::from(OwnedFd::from(f)));
        files((control, data), generation, &device, count, || {
            confine(Serves::Files).map(drop)
        })
    })();
    if served.is_ok() { 0 } else { 1 }
}

/// The VM's mediated client, in the owner's modes, and its one export of
/// every slot, served from the host FUSE device of the files stage. The
/// export confirms every slot with the owner before `confine` runs and
/// before the first kernel request.
pub(super) fn files(
    lanes: exact::Channels,
    generation: [u8; 32],
    device: &impl fuse_dev::Device,
    count: usize,
    confine: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let client = exact_file::Client::from_owner(generation, lanes, count)?;
    let export = Arc::<dyn DynFileSystem>::from(client.export_set()?);
    drop(client);
    confine()?;
    fuse_dev::serve(device, export)
}

/// The VM's folders backend, served from a host FUSE device: `restrict`
/// (no new privileges, Landlock) runs before the view starts its reader
/// thread, `filter` (the allow-list on every thread) after the proxy
/// answered HELLO and before the first kernel request.
pub(super) fn folders(
    stream: UnixStream,
    device: &impl fuse_dev::Device,
    restrict: impl FnOnce() -> io::Result<()>,
    filter: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    restrict()?;
    // One FUSE thread: `serve` runs on this one. The filter gives this view
    // no poll, so a second request in flight ends it (see `confine`).
    let fs = Arc::new(TreeViewFs::new(stream)?.one_request_at_a_time());
    filter()?;
    fuse_dev::serve(device, fs)
}

fn fd(ctl: &UnixStream, tag: &[u8]) -> io::Result<OwnedFd> {
    match jail_boot::recv_ctl(ctl.as_raw_fd())? {
        Some((t, Some(f))) if t == tag => Ok(f),
        _ => Err(unsupported("missing private filtered jail descriptor")),
    }
}
/// R8: `__jail-view folders`: fd 1 = the folders device, fd 3 = the folder
/// proxy's TreeFs stream, fd 0 and fd 2 /dev/null; nothing else above
/// stdio. Returns the command and its watch: a clone of the stream, so a
/// proxy that ends stops the run.
fn folders_command_at(
    exe: &str,
    device: File,
    stream: UnixStream,
) -> io::Result<(Command, Vec<UnixStream>)> {
    let watch = stream.try_clone()?;
    let mut cmd = Command::new(exe);
    cmd.args([VIEW_MODE, FOLDERS])
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::from(OwnedFd::from(device)))
        .stderr(Stdio::null());
    at_fd_3(&mut cmd, OwnedFd::from(stream));
    Ok((cmd, vec![watch]))
}
/// F5: `__jail-view files <gen> <count>`: fd 0 control (the owner's first
/// frame there states every mode), fd 1 bytes, fd 3 = the one files device;
/// nothing else above stdio. Returns the command and its watch: a clone of
/// the control lane.
fn files_command_at(
    exe: &str,
    device: File,
    view: exact::View,
) -> io::Result<(Command, Vec<UnixStream>)> {
    if view.slots.is_empty() {
        return Err(unsupported("no exact file to serve"));
    }
    let count = view.slots.len().to_string();
    let (control, data) = view.channels;
    let watch = control.try_clone()?;
    let generation: String = view.generation.iter().map(|b| format!("{b:02x}")).collect();
    let mut cmd = Command::new(exe);
    cmd.args([VIEW_MODE, FILES, &generation, &count])
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::from(OwnedFd::from(control)))
        .stdout(Stdio::from(OwnedFd::from(data)))
        .stderr(Stdio::null());
    at_fd_3(&mut cmd, OwnedFd::from(device));
    Ok((cmd, vec![watch]))
}
/// The helper's pre-exec: no new privileges, killed with its parent, and
/// `fd` at 3 (`FILES_DEVICE`, `FOLDERS_STREAM`) with nothing above it.
fn at_fd_3(cmd: &mut Command, fd: OwnedFd) {
    const AT: RawFd = 3;
    const _: () = assert!(FILES_DEVICE == AT && FOLDERS_STREAM == AT);
    let parent = std::process::id() as libc::pid_t;
    // SAFETY: async-signal-safe calls only, between fork and exec. The hook
    // owns `fd`: the command holds it until it is dropped after spawn, and
    // the helper is then its only holder.
    unsafe {
        cmd.pre_exec(move || {
            let raw = fd.as_raw_fd();
            // Checks first: once `fd` moves to 3, it can have taken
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
            let high = libc::fcntl(raw, libc::F_DUPFD_CLOEXEC, AT + 1);
            if high < 0
                || libc::dup2(high, AT) < 0
                || libc::syscall(
                    libc::SYS_close_range,
                    (AT + 1) as u32,
                    u32::MAX,
                    libc::CLOSE_RANGE_CLOEXEC,
                ) < 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}
/// R8: the folders helper's entry (`lib.rs`): `__jail-view folders`, fd 1
/// the device, fd 3 the stream; fd 0 is unused. Exit 0 only when the kernel
/// ends the connection (ENODEV): `Helper::finish` reads that as its end.
pub(crate) fn serve_folders(_zero: OwnedFd, device: OwnedFd, args: &[OsString]) -> i32 {
    // SAFETY: credential getters without arguments.
    let (uid, euid) = unsafe { (libc::getuid(), libc::geteuid()) };
    if uid != euid || uid == 0 || args != [FOLDERS] {
        return 2;
    }
    let device = File::from(device);
    if fuse_device(&device).is_err() {
        return 1;
    }
    // SAFETY: the launcher placed the stream at fd 3 for this mode only.
    let stream = File::from(unsafe { OwnedFd::from_raw_fd(FOLDERS_STREAM) });
    let served = match stream.metadata() {
        Ok(m) if m.file_type().is_socket() => folders(
            UnixStream::from(OwnedFd::from(stream)),
            &device,
            || restrict().map(drop),
            || filter(Serves::Folders),
        ),
        _ => Err(unsupported("folders stream is not a socket")),
    };
    if served.is_ok() { 0 } else { 1 }
}
/// Cancels the run when the helper exits or any watched lane hangs up.
fn monitor(child: &Child, peers: Vec<UnixStream>, stop: Stop) -> io::Result<JoinHandle<()>> {
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id(), 0) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    let pid = unsafe { OwnedFd::from_raw_fd(raw as i32) };
    thread::Builder::new()
        .name("jail-view-lifeline".into())
        .spawn(move || {
            let mut fds: Vec<_> = std::iter::once((pid.as_raw_fd(), libc::POLLIN))
                .chain(peers.iter().map(|p| (p.as_raw_fd(), libc::POLLRDHUP)))
                .map(|(fd, events)| libc::pollfd {
                    fd,
                    events,
                    revents: 0,
                })
                .collect();
            loop {
                if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) } >= 0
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
    /// One stage's helper and its monitor. No `INIT_PID` here: `Helpers`
    /// attaches PID 1 once, after every helper serves its stage.
    pub(super) fn spawn(
        mut cmd: Command,
        watches: Vec<UnixStream>,
        stop: &Stop,
    ) -> io::Result<Self> {
        let mut owner = Self {
            child: cmd.spawn()?,
            monitor: None,
        };
        drop(cmd); // no extra device holder surviving an unexpected helper death
        owner.monitor = Some(monitor(&owner.child, watches, stop.clone())?);
        Ok(owner)
    }
    /// The helper exits 0 only when the kernel ended its connection.
    fn wait_served(&mut self) -> Result<(), Failure> {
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

/// What the boot owner serves the launcher's private FUSE stages from.
pub(super) struct Served {
    /// The `folders` stage: the folder proxy's TreeFs stream.
    pub(super) folders: Option<UnixStream>,
    /// The `files` stage: the mediated lanes to the manager's owner.
    pub(super) files: Option<exact::View>,
}

/// Every stage helper of one run (F5). One `DEVICE` per stage, in stage
/// order, then one `INIT_PID`; at the end one `UNMOUNTED` for every stage.
/// The run keeps ONE drain witness, written from `finish`.
pub(super) struct Helpers(Vec<Helper>);
impl Helpers {
    /// `helped`: set before the first helper spawn.
    pub(super) fn start(
        ctl: &UnixStream,
        served: Served,
        stop: &Stop,
        helped: &mut bool,
    ) -> io::Result<Self> {
        Self::start_at("/proc/self/exe", ctl, served, stop, helped)
    }
    fn start_at(
        exe: &str,
        ctl: &UnixStream,
        served: Served,
        stop: &Stop,
        helped: &mut bool,
    ) -> io::Result<Self> {
        let Served { folders, files } = served;
        if folders.is_none() && files.is_none() {
            return Err(unsupported("no private jail stage to serve"));
        }
        // The launcher sends every device before it verifies any root, so
        // none of its stages waits on a helper that is not yet started.
        let folders_device = folders.is_some().then(|| device(ctl)).transpose()?;
        let files_device = files.is_some().then(|| device(ctl)).transpose()?;
        announce_confinement()?;
        let mut commands = Vec::with_capacity(2);
        if let (Some(device), Some(stream)) = (folders_device, folders) {
            commands.push(folders_command_at(exe, device, stream)?);
        }
        if let (Some(device), Some(view)) = (files_device, files) {
            commands.push(files_command_at(exe, device, view)?);
        }
        let mut helpers = Self(Vec::with_capacity(commands.len()));
        *helped = true;
        for (cmd, watches) in commands {
            helpers.0.push(Helper::spawn(cmd, watches, stop)?);
        }
        stop.attach_pid(fd(ctl, frame::INIT_PID)?)?;
        Ok(helpers)
    }
    /// A sent `UNMOUNTED` only after waitpid and the non-lazy removal of
    /// every stage, which uncovered the very same private underlay. Neither
    /// HUP nor a clock proves drain. Then every helper is waited.
    pub(super) fn finish(mut self, ctl: &UnixStream) -> Result<(), Failure> {
        if !matches!(jail_boot::recv_ctl(ctl.as_raw_fd()), Ok(Some((tag, None))) if tag == frame::UNMOUNTED)
        {
            return Err(Failure::Unmount);
        }
        // Wait each one, even after a failure: the first failure is the cause.
        self.0
            .iter_mut()
            .map(Helper::wait_served)
            .fold(Ok(()), Result::and)
    }
}
fn device(ctl: &UnixStream) -> io::Result<File> {
    let device = File::from(fd(ctl, frame::DEVICE)?);
    fuse_device(&device)?;
    Ok(device)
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
    /// Spawns `cmd`, again on ETXTBSY for up to 2 s: another test thread
    /// that forks while `std::fs::write` holds the stand-in script open for
    /// write gives its child a copy of that descriptor until the child execs.
    fn spawn(cmd: &mut Command) -> std::process::Child {
        let start = std::time::Instant::now();
        loop {
            match cmd.spawn() {
                Err(e)
                    if e.raw_os_error() == Some(libc::ETXTBSY)
                        && start.elapsed() < std::time::Duration::from_secs(2) =>
                {
                    thread::sleep(std::time::Duration::from_millis(10));
                }
                spawned => return spawned.unwrap(),
            }
        }
    }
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
    #[test]
    fn the_files_view_takes_a_generation_and_a_count() {
        let generation = "0a".repeat(32);
        let args = |count: &str| -> Vec<OsString> {
            [FILES, generation.as_str(), count]
                .map(OsString::from)
                .to_vec()
        };
        assert_eq!(files_args(&args("2")).unwrap(), ([10; 32], 2));
        assert_eq!(files_args(&args("50000")).unwrap().1, 50_000);
        for count in [
            "",
            "0",
            "01",
            "+1",
            "-1",
            "1,1",
            "ro",
            "ro,rw",
            "1 ",
            "99999999999999999999999",
        ] {
            assert!(files_args(&args(count)).is_none(), "{count:?}");
        }
        let upper = "0A".repeat(32);
        for bad in [
            vec![FILES, upper.as_str(), "1"],
            vec![FILES, &generation[2..], "1"],
            vec!["view", generation.as_str(), "1"],
            vec![FILES, generation.as_str()],
            vec![FILES, generation.as_str(), "1", "1"],
        ] {
            let bad: Vec<OsString> = bad.into_iter().map(OsString::from).collect();
            assert!(files_args(&bad).is_none(), "{bad:?}");
        }
    }
    /// The owner states every mode: a view of another slot count never
    /// reaches the confinement or a kernel request.
    #[test]
    fn a_files_view_of_another_count_does_not_start() {
        use crate::sealed::exact_file::Owner;
        const G: [u8; 32] = [9; 32];
        for (granted, count) in [(1, 2), (2, 1)] {
            let slots = (0..granted)
                .map(|_| {
                    (
                        tempfile::tempfile().unwrap(),
                        iii_filesystem::GrantMode::ReadOnly,
                    )
                })
                .collect();
            let (owner, lanes) = Owner::new(G, slots).unwrap();
            let device = Ended(tempfile::tempfile().unwrap());
            let started = files(lanes, G, &device, count, || {
                panic!("confined with {count} of {granted}")
            });
            let error = started.expect_err("another count started");
            assert_eq!(error.raw_os_error(), Some(libc::EACCES), "{error}");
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
        assert_eq!(args, [VIEW_MODE, FILES, &"07".repeat(32), "3"]);
        let mut child = spawn(&mut cmd);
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
    /// The kernel protocol itself is tested in `iii_filesystem::fuse_dev`;
    /// the view in `folder_proxy::view_tests`.
    #[test]
    fn folders_start_on_a_live_proxy_and_end_cleanly_only_on_enodev() {
        use std::cell::Cell;
        let d = tempfile::tempdir().unwrap();
        let (stream, _manager, served) = crate::folder_proxy::test_proxy(&[(d.path(), true)]);
        let order = Cell::new(Vec::new());
        let step = |name| {
            let mut v = order.take();
            v.push(name);
            order.set(v);
            Ok(())
        };
        folders(stream, &Unmounted, || step("restrict"), || step("filter")).unwrap();
        assert_eq!(order.take(), ["restrict", "filter"]);
        // The view's end closes the stream: the proxy drains.
        served.join().unwrap().unwrap();
        // No proxy (a closed or a silent peer, or stale bytes): no filter.
        let (closed, peer) = UnixStream::pair().unwrap();
        drop(peer);
        let (mut stale, peer) = UnixStream::pair().unwrap();
        use std::io::Write;
        stale.write_all(b"stale bytes, not a reply").unwrap();
        stale.shutdown(std::net::Shutdown::Write).unwrap();
        for stream in [closed, peer] {
            let started = folders(
                stream,
                &Unmounted,
                || Ok(()),
                || panic!("filtered without a proxy"),
            );
            assert!(started.is_err());
        }
    }
    #[test]
    fn folders_mode_refuses_other_arguments_and_a_device_that_is_not_fuse() {
        // SAFETY: credential getters without arguments.
        let (uid, euid) = unsafe { (libc::getuid(), libc::geteuid()) };
        // Credentials and arguments are refused first (2), then the device
        // (1), both before fd 3 is taken.
        let device_code = if uid != euid || uid == 0 { 2 } else { 1 };
        let serve = |args: &[&str]| {
            let (zero, _) = UnixStream::pair().unwrap();
            let not_fuse = tempfile::tempfile().unwrap();
            let args: Vec<OsString> = args.iter().map(OsString::from).collect();
            serve_folders(zero.into(), not_fuse.into(), &args)
        };
        for args in [&[][..], &[FOLDERS, "2"], &[FILES], &["folders "]] {
            assert_eq!(serve(args), 2, "{args:?}");
        }
        assert_eq!(serve(&[FOLDERS]), device_code);
    }
    /// The helper command: the device at fd 1, the stream at fd 3, fd 0 and
    /// fd 2 /dev/null, nothing else above stdio, no new privileges; the
    /// watch is a clone of the stream. A script that execs `sleep` stands in
    /// for the helper.
    #[test]
    fn the_folders_command_places_the_stream_at_fd_3() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("helper");
        std::fs::write(&exe, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let (stream, _proxy) = UnixStream::pair().unwrap();
        let identity = |m: std::fs::Metadata| (m.dev(), m.ino());
        let of = |fd: RawFd| identity(std::fs::metadata(format!("/proc/self/fd/{fd}")).unwrap());
        let lane = of(stream.as_raw_fd());
        let device = tempfile::tempfile().unwrap();
        let expected = identity(device.metadata().unwrap());
        let null = identity(std::fs::metadata("/dev/null").unwrap());
        let (mut cmd, watches) = folders_command_at(exe.to_str().unwrap(), device, stream).unwrap();
        let [watch] = &watches[..] else {
            panic!("one watch")
        };
        assert_eq!(of(watch.as_raw_fd()), lane);
        let args: Vec<_> = cmd.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args, [VIEW_MODE, FOLDERS]);
        let mut child = spawn(&mut cmd);
        drop(cmd);
        let proc = std::path::Path::new("/proc").join(child.id().to_string());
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
                seen = Some((open, [at(0), at(1), at(2), at(3)], status));
                break;
            }
            thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = child.kill();
        child.wait().unwrap();
        let (open, placed, status) = seen.expect("the helper ran");
        assert_eq!(open, [0, 1, 2, 3]);
        assert_eq!(placed, [null, expected, null, lane]);
        assert!(status.contains("NoNewPrivs:\t1"), "{status}");
    }
    #[test]
    fn clean_helper_exit_without_exact_unmount_message_is_not_a_drain() {
        use std::io::Write;
        let (ctl, peer) = jail_boot::seqpacket_pair().unwrap();
        let mut peer = UnixStream::from(peer);
        peer.write_all(b"ready").unwrap();
        drop(peer);
        let owner = Helpers(vec![Helper {
            child: Command::new("/bin/true").spawn().unwrap(),
            monitor: None,
        }]);
        assert!(owner.finish(&UnixStream::from(ctl)).is_err());
    }
    #[test]
    fn idle_endpoint_loss_stops_only_attached_inert_child() {
        let (host, read) = UnixStream::pair().unwrap();
        let mut jail = Command::new("/bin/sleep").arg("10").spawn().unwrap();
        let mut helper = Command::new("/bin/sleep").arg("10").spawn().unwrap();
        let stop = Stop::default();
        stop.attach(&jail).unwrap();
        let watch = monitor(&helper, vec![read], stop).unwrap();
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
            let helper = Helpers(vec![Helper {
                child: Command::new(exe).spawn().unwrap(),
                monitor: None,
            }]);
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

    fn helper(script: &str) -> Helper {
        Helper {
            child: Command::new("/bin/sh")
                .args(["-c", script])
                .spawn()
                .unwrap(),
            monitor: None,
        }
    }
    /// One `UNMOUNTED` for every stage, then every helper is waited, also
    /// after one fails; the first failure is the run's.
    #[test]
    fn one_unmount_receipt_then_every_helper_is_waited() {
        use std::io::Write;
        for (scripts, expected) in [
            (vec!["exit 0", "exit 0"], Ok(())),
            (vec!["exit 1", "sleep 0.3; exit 0"], Err("helper")),
            (vec!["exit 0", "exit 1"], Err("helper")),
        ] {
            let (ctl, peer) = jail_boot::seqpacket_pair().unwrap();
            UnixStream::from(peer).write_all(frame::UNMOUNTED).unwrap();
            let helpers = Helpers(scripts.iter().map(|s| helper(s)).collect());
            let started = std::time::Instant::now();
            let result = helpers.finish(&UnixStream::from(ctl));
            assert_eq!(
                result.map_err(|e| match e {
                    Failure::HelperWait => "helper",
                    _ => "other",
                }),
                expected
            );
            // The slow helper was waited, not killed by a drop.
            if scripts[1].starts_with("sleep") {
                assert!(started.elapsed() >= std::time::Duration::from_millis(250));
            }
        }
        // Without the receipt no helper counts: a second stage is no proof.
        let (ctl, peer) = jail_boot::seqpacket_pair().unwrap();
        drop(peer);
        let helpers = Helpers(vec![helper("exit 0"), helper("exit 0")]);
        assert!(matches!(
            helpers.finish(&UnixStream::from(ctl)),
            Err(Failure::Unmount)
        ));
    }
    /// A hang-up on any watched lane of a stage cancels the run.
    #[test]
    fn a_hang_up_on_any_watch_stops_the_run() {
        for lost in 0..3 {
            let pairs: Vec<_> = (0..3).map(|_| UnixStream::pair().unwrap()).collect();
            let (hosts, watches): (Vec<_>, Vec<_>) = pairs.into_iter().unzip();
            let mut jail = Command::new("/bin/sleep").arg("10").spawn().unwrap();
            let mut helper = Command::new("/bin/sleep").arg("10").spawn().unwrap();
            let stop = Stop::default();
            stop.attach(&jail).unwrap();
            let watch = monitor(&helper, watches, stop).unwrap();
            drop(hosts.into_iter().nth(lost));
            watch.join().unwrap();
            assert!(!jail.wait().unwrap().success());
            assert!(helper.try_wait().unwrap().is_none());
            helper.kill().unwrap();
            helper.wait().unwrap();
        }
    }
    /// Every stage's device is checked before any helper starts or PID 1 is
    /// attached, and a run with no stage has no helpers: none ran (`helped`).
    #[test]
    fn helpers_start_only_from_fuse_devices_in_stage_order() {
        let (ctl, peer) = jail_boot::seqpacket_pair().unwrap();
        let ctl = UnixStream::from(ctl);
        let stop = Stop::default();
        let mut helped = false;
        let none = Served {
            folders: None,
            files: None,
        };
        assert!(Helpers::start(&ctl, none, &stop, &mut helped).is_err());
        // A folders stage whose device is a plain file never reaches a command.
        let not_fuse = tempfile::tempfile().unwrap();
        crate::sealed::handoff::packet::send(&peer, frame::DEVICE, &[not_fuse.as_raw_fd()])
            .unwrap();
        let (stream, _proxy) = UnixStream::pair().unwrap();
        let served = Served {
            folders: Some(stream),
            files: None,
        };
        assert!(Helpers::start(&ctl, served, &stop, &mut helped).is_err());
        // A missing device is no stage either.
        drop(peer);
        let (stream, _proxy) = UnixStream::pair().unwrap();
        let served = Served {
            folders: Some(stream),
            files: None,
        };
        assert!(Helpers::start(&ctl, served, &stop, &mut helped).is_err());
        assert!(!helped);
    }
    /// `helped` is set before the first helper spawn: a spawn that then
    /// fails (no such program here) still counts as a helper that ran.
    #[test]
    fn a_helper_spawn_marks_the_run_helped_before_it_can_fail() {
        let Ok(fuse) = File::options().read(true).write(true).open("/dev/fuse") else {
            eprintln!("[skip] no /dev/fuse");
            return;
        };
        let (ctl, peer) = jail_boot::seqpacket_pair().unwrap();
        let ctl = UnixStream::from(ctl);
        crate::sealed::handoff::packet::send(&peer, frame::DEVICE, &[fuse.as_raw_fd()]).unwrap();
        let (stream, _proxy) = UnixStream::pair().unwrap();
        let served = Served {
            folders: Some(stream),
            files: None,
        };
        let mut helped = false;
        let missing = "/nonexistent/iii-jail-view";
        let error = Helpers::start_at(missing, &ctl, served, &Stop::default(), &mut helped);
        assert_eq!(error.err().map(|e| e.kind()), Some(io::ErrorKind::NotFound));
        assert!(helped);
    }
}
