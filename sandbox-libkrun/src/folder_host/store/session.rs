// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Only this module starts a mount. The platform mount helper returns the very
//! open file description it just attached, not a path or a publisher assertion.
use super::{
    PinId, Publisher, denied,
    placement::{PROJECT, Placement, Project},
};
use crate::sealed::handoff::packet;
use std::{
    fs::File,
    io::{self, Read},
    net::Shutdown,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{
            fs::{FileTypeExt, MetadataExt},
            net::UnixStream,
            process::CommandExt,
        },
    },
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const LIMIT: Duration = Duration::from_secs(5);
const TOOL: &str = "/usr/bin/fusermount3";
/// A non-root `fusermount3 -u` reads this to find the caller's mount (libfuse
/// `may_unmount`). The mount itself works without it; the detach does not.
pub(in crate::folder_host) const MTAB: &str = "/etc/mtab";
/// Whether this host could detach a folder that the publisher mounts: `mtab`
/// must open to the kernel's own mount list (a procfs file, as through the
/// link to `../proc/self/mounts`). A static file can lack the mount's entry.
pub(in crate::folder_host) fn unmount_ready(mtab: &std::path::Path) -> bool {
    let Ok(file) = File::open(mtab) else {
        return false;
    };
    let mut buf = std::mem::MaybeUninit::<libc::statfs>::uninit();
    file.metadata().is_ok_and(|m| m.is_file())
        // SAFETY: live descriptor and writable statfs output, read only on success.
        && unsafe {
            libc::fstatfs(file.as_raw_fd(), buf.as_mut_ptr()) == 0
                && buf.assume_init().f_type == libc::PROC_SUPER_MAGIC
        }
}
struct Process(Child);
impl Process {
    fn success(&mut self) -> io::Result<()> {
        let until = Instant::now() + LIMIT;
        loop {
            if let Some(status) = self.0.try_wait()? {
                return if status.success() {
                    Ok(())
                } else {
                    Err(io::Error::other(format!(
                        "publisher command failed: {status}"
                    )))
                };
            }
            if Instant::now() >= until {
                return Err(io::ErrorKind::TimedOut.into());
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
    fn reap(&mut self) -> io::Result<()> {
        if self.0.try_wait()?.is_none() {
            self.0.kill()?;
        }
        self.0.wait()?;
        Ok(())
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.reap();
    }
}
fn command(exe: &str) -> Command {
    let mut cmd = Command::new(exe);
    cmd.env_clear()
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    // SAFETY: this child-only syscall marks unrelated inherited fds CLOEXEC;
    // no allocation or process-global environment changes after fork.
    unsafe {
        cmd.pre_exec(|| {
            if libc::syscall(
                libc::SYS_close_range,
                3u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) < 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd
}
fn device(name: &str) -> io::Result<File> {
    let path = format!("{PROJECT}/{name}");
    let (local, comm) = UnixStream::pair()?;
    local.set_read_timeout(Some(LIMIT))?;
    let mut mount = Process(
        command(TOOL)
            .env("_FUSE_COMMFD", "1")
            .args([
                "-o",
                "rw,nosuid,nodev,noexec,allow_other,default_permissions",
                "--",
                &path,
            ])
            .stdout(Stdio::from(OwnedFd::from(comm)))
            .spawn()?,
    );
    let (len, fds) = packet::receive(&local, &mut [0])?;
    let [fd]: [File; 1] = fds
        .try_into()
        .map_err(|_| denied("expected one bound FUSE device"))?;
    let meta = fd.metadata()?;
    if len != 1 || !meta.file_type().is_char_device() || meta.rdev() != libc::makedev(10, 229) {
        return Err(denied("mount tool did not return /dev/fuse"));
    }
    mount.success()?;
    Ok(fd)
}

/// The publisher process: this binary in its hidden mode, with the writer
/// connection and the device as its only descriptors.
pub(super) fn publisher_process(peer: UnixStream, device: File) -> Command {
    let mut cmd = publisher_exec(peer, device);
    let parent = std::process::id() as libc::pid_t;
    // SAFETY: only prctl/getppid/errno between fork and exec. The publisher
    // can consume the device but cannot elevate via another fusermount3 or set-ID tool.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
            {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        });
    }
    cmd
}
#[cfg(not(test))]
fn publisher_exec(peer: UnixStream, device: File) -> Command {
    let mut cmd = command("/proc/self/exe");
    cmd.arg(super::publisher::MODE)
        .stdin(Stdio::from(OwnedFd::from(peer)))
        .stdout(Stdio::from(device));
    cmd
}
/// A test binary does not dispatch the hidden mode (only `main` does), and
/// libtest prints its report on fd 1. Run the one test that serves the mode,
/// with the device on fd 2.
#[cfg(test)]
fn publisher_exec(peer: UnixStream, device: File) -> Command {
    use super::publisher::tests::{PROCESS, PROCESS_ENV};
    let mut cmd = command("/proc/self/exe");
    cmd.args(["--exact", PROCESS, "--test-threads=1", "-q"])
        .env(PROCESS_ENV, "1")
        .stdin(Stdio::from(OwnedFd::from(peer)))
        .stderr(Stdio::from(device));
    cmd
}

pub(super) struct Session {
    pub(super) placement: Arc<Placement>,
    device: Arc<Mutex<Option<File>>>,
    process: Option<Process>,
    rpc: Option<UnixStream>,
    writer: Option<JoinHandle<io::Result<()>>>,
    detach: bool,
}
impl Session {
    pub(super) fn start(project: Project, publisher: Publisher) -> io::Result<(Self, PinId)> {
        let (name, underlay) = project.create_target()?;
        let fd = match device(&name) {
            Ok(fd) => fd,
            Err(e) => {
                project.discard(&name, &underlay)?;
                return Err(e);
            }
        };
        let placement = Arc::new(project.capture(name, underlay)?);
        let mut session = Self {
            placement,
            device: Arc::new(Mutex::new(Some(fd.try_clone()?))),
            process: None,
            rpc: None,
            writer: None,
            detach: true,
        };
        let (mut rpc, peer) = UnixStream::pair()?;
        rpc.set_read_timeout(Some(LIMIT))?;
        let mut cmd = publisher_process(peer, fd);
        session.process = Some(Process(cmd.spawn()?));
        // Command retains its configured stdio. Do not keep another device fd:
        // closing the child must abort pending kernel requests on startup loss.
        drop(cmd);
        let mut ready = [0];
        rpc.read_exact(&mut ready)?;
        if ready != *b"P" {
            return Err(denied("publisher startup failed"));
        }
        rpc.set_read_timeout(None)?;
        session.rpc = Some(rpc.try_clone()?);
        session.writer = Some(
            thread::Builder::new()
                .name("iii-note-writer".into())
                .spawn(move || publisher.serve_writer(rpc))?,
        );
        // A device not actually being served can hang getattr. Terminating the
        // last device holder releases the kernel waiter before we join it.
        let p = session.placement.clone();
        let (tx, rx) = mpsc::channel();
        let probe = thread::Builder::new()
            .name("iii-note-root".into())
            .spawn(move || {
                let _ = tx.send(p.folder_id());
            })?;
        let id = rx.recv_timeout(LIMIT);
        if id.is_err() {
            session.stop()?;
        }
        probe
            .join()
            .map_err(|_| io::Error::other("publisher root check panicked"))?;
        let id = id.map_err(|_| io::ErrorKind::TimedOut)??;
        if id.mount == session.placement.project.id.mount {
            return Err(denied("publisher is not a distinct mount"));
        }
        Ok((session, id))
    }
    pub(super) fn proof(&self) -> io::Result<Proof> {
        let process = &self.process.as_ref().ok_or(io::ErrorKind::NotConnected)?.0;
        // SAFETY: unreaped direct child cannot have its PID reused. pidfd_open
        // returns a fresh CLOEXEC fd for precisely this process, or an error.
        let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, process.id(), 0) };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        let pid = unsafe { OwnedFd::from_raw_fd(raw as i32) };
        Ok(Proof {
            pid,
            device: self.device.clone(),
            rpc: self
                .rpc
                .as_ref()
                .ok_or(io::ErrorKind::NotConnected)?
                .try_clone()?,
            placement: self.placement.clone(),
        })
    }
    pub(super) fn active(&mut self) -> io::Result<()> {
        if self
            .process
            .as_mut()
            .ok_or(io::ErrorKind::NotConnected)?
            .0
            .try_wait()?
            .is_some()
            || self.writer.as_ref().is_none_or(JoinHandle::is_finished)
        {
            return Err(denied("publisher exited"));
        }
        Ok(())
    }
    /// Once admission is possible, unwinding alone is not permission to detach.
    pub(super) fn armed(&mut self) {
        self.detach = false;
    }
    pub(super) fn drained(&mut self) {
        self.detach = true;
    }
    pub(super) fn stop(&mut self) -> io::Result<()> {
        let detach = std::mem::take(&mut self.detach);
        self.device.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(rpc) = self.rpc.take() {
            let _ = rpc.shutdown(Shutdown::Both);
        }
        if let Some(mut child) = self.process.take() {
            child.reap()?;
        }
        let writer = self
            .writer
            .take()
            .map(|t| {
                t.join()
                    .map_err(|_| io::Error::other("publisher RPC panicked"))?
            })
            .transpose();
        if detach {
            self.placement.check()?;
            // Readers already drained and the device disconnected. Lazy detach
            // accommodates unrelated host editor fds without reusing the target.
            Process(
                command(TOOL)
                    .args(["-u", "-z", "--", &self.placement.path])
                    .spawn()?,
            )
            .success()?;
            self.placement
                .project
                .discard(&self.placement.name, &self.placement.underlay)?;
        }
        writer.map(|_| ())
    }
}
pub(super) struct Proof {
    pid: OwnedFd,
    device: Arc<Mutex<Option<File>>>,
    rpc: UnixStream,
    pub(super) placement: Arc<Placement>,
}
impl Proof {
    pub(super) fn check(&self) -> io::Result<()> {
        let device = super::lock(&self.device)?;
        let fd = device
            .as_ref()
            .ok_or_else(|| denied("publisher connection retired"))?;
        // POLLERR is unconditional for an aborted Linux FUSE connection. Do not
        // read, clone to a new connection, or consume a kernel request on this fd.
        let mut fds = [
            libc::pollfd {
                fd: fd.as_raw_fd(),
                events: 0,
                revents: 0,
            },
            libc::pollfd {
                fd: self.pid.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: self.rpc.as_raw_fd(),
                events: libc::POLLRDHUP,
                revents: 0,
            },
        ];
        // SAFETY: fixed array lives through the zero-timeout poll. Any error,
        // exited child or closed writer is terminal, not positive evidence.
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, 0) } != 0 {
            return Err(denied("lost owned writer or publisher process"));
        }
        self.placement.check()
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
