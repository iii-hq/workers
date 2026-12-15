//! Serve only the device created by our matching private launcher, using the
//! connected data lane from FRV1. The helper is outside the guest PID namespace.
use super::{drain::Failure, frame, owner::Stop, unsupported};
use crate::cli::jail_boot;
use std::{
    fs::File,
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{
            fs::{FileTypeExt, MetadataExt},
            net::UnixStream,
            process::CommandExt,
        },
    },
    process::{Child, Command, Stdio},
    thread::{self, JoinHandle},
};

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
        let m = device.metadata()?;
        if !m.file_type().is_char_device() || m.rdev() != libc::makedev(10, 229) {
            return Err(unsupported("launcher did not supply a FUSE device"));
        }
        let watch = endpoint.try_clone()?;
        let mut cmd = Command::new("/usr/bin/python3");
        cmd.env_clear()
            .current_dir("/")
            .args(["-I", "-B", "-c", include_str!("filtered.py")])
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
    #[test]
    fn python_reader_uses_existing_live_protocol_on_one_socket() {
        use iii_filesystem::{FlatRead, serve_flat_read};
        struct Notes(bool);
        impl FlatRead for Notes {
            fn list(&mut self) -> io::Result<Vec<(u64, Vec<u8>)>> {
                let mut names = vec![(2, b"first".to_vec())];
                if self.0 {
                    names.push((3, b"second".to_vec()));
                }
                self.0 = true;
                Ok(names)
            }
            fn lookup(&mut self, name: &[u8]) -> io::Result<(u64, u64)> {
                if name == b"second" && self.0 {
                    Ok((3, 5))
                } else {
                    Err(io::ErrorKind::NotFound.into())
                }
            }
            fn size(&mut self, node: u64) -> io::Result<u64> {
                assert_eq!(node, 3);
                Ok(5)
            }
            fn bytes(&mut self, node: u64, off: u64, count: u32) -> io::Result<Vec<u8>> {
                assert_eq!((node, off, count), (3, 1, 2));
                Ok(b"ew".to_vec())
            }
        }
        let (host, peer) = UnixStream::pair().unwrap();
        let serving = thread::spawn(move || serve_flat_read(host, Notes(false)));
        let script = concat!(
            "__name__ = 'reader_test'\n",
            include_str!("filtered.py"),
            r#"
r = Reader(socket.socket(fileno=0))
assert r.entries() == [(2,b'first')]
for name in (b'.III', b'absent'):
    try: r.lookup(name)
    except Status as e: assert e.errno == errno.ENOENT
    else: raise AssertionError('expected ENOENT')
assert r.entries() == [(2,b'first'),(3,b'second')]
assert r.lookup(b'second') == (3,5)
assert r.size(3) == 5 and r.read(3,1,2) == b'ew'
"#
        );
        let status = Command::new("/usr/bin/python3")
            .args(["-I", "-B", "-c", script])
            .env_clear()
            .stdin(Stdio::from(OwnedFd::from(peer)))
            .status()
            .unwrap();
        serving.join().unwrap().unwrap();
        assert!(status.success());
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
