//! Serve only the device created by our matching private launcher, using the
//! connected data lane from FRV1. The helper is outside the guest PID namespace.
//! It is this binary (`__jail-view`) with the VM's view backend and the
//! vendored virtio-fs server behind `iii_filesystem::fuse_dev`.
use super::{
    confine::{confine, probe},
    drain::Failure,
    frame,
    owner::Stop,
    unsupported,
};
use crate::cli::jail_boot;
use iii_filesystem::{LiveViewFs, fuse_dev};
use std::{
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
            confine(fd).map(drop)
        })
    });
    if served.is_ok() { 0 } else { 1 }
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
impl Helper {
    pub fn start(ctl: &UnixStream, endpoint: UnixStream, stop: &Stop) -> io::Result<Self> {
        let device = File::from(fd(ctl, frame::DEVICE)?);
        fuse_device(&device)?;
        // The view's own stderr is /dev/null: say here, once per start, that
        // it will run without Landlock, or why it cannot start.
        use std::io::Write;
        match probe() {
            Ok(None) => {}
            Ok(Some(line)) => {
                let _ = writeln!(io::stderr(), "{line}");
            }
            Err(line) => {
                let _ = writeln!(io::stderr(), "{line}");
                return Err(io::Error::other(line));
            }
        }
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
