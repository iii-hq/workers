// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Owner: agent B1. macOS has no `SOCK_CLOEXEC`, `pipe2` or
//! `MSG_CMSG_CLOEXEC`: each sealed descriptor is made, then marked
//! close-on-exec, under one process-wide lock that every spawn of the daemon
//! also takes (P40 WEAKER). `spawn_clean` is `posix_spawn` with
//! `POSIX_SPAWN_CLOEXEC_DEFAULT` and the cdhash check (P36, P37).
//!
//! The child starts suspended (`POSIX_SPAWN_START_SUSPENDED`): it has its
//! image and its kept descriptors, but runs no instruction until its cdhash
//! equals this process's. A swapped image is killed before its first
//! instruction, so it never uses a kept descriptor.

use super::super::{CleanChild, MAX_RECEIVED_FDS, Spawn};
use std::cell::RefCell;
use std::ffi::{CStr, CString};
use std::io;
use std::marker::PhantomData;
use std::mem::{size_of, zeroed};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn csops(
        pid: libc::pid_t,
        ops: libc::c_uint,
        useraddr: *mut libc::c_void,
        usersize: libc::size_t,
    ) -> libc::c_int;
    fn posix_spawn_file_actions_addinherit_np(
        actions: *mut libc::posix_spawn_file_actions_t,
        fd: libc::c_int,
    ) -> libc::c_int;
}

/// `<sys/codesign.h>`: the code directory hash of a process's main image.
const CS_OPS_CDHASH: libc::c_uint = 5;
/// `CS_CDHASH_LEN`: the kernel answers only a buffer of exactly this size.
const CDHASH_LEN: usize = 20;
/// The most descriptors one spawn keeps (as the Linux body).
const MAX_KEPT: usize = 64;

static FD_LOCK: Mutex<()> = Mutex::new(());

thread_local! {
    /// This thread's hold on [`FD_LOCK`]: how many guards, and the lock.
    /// Re-entrant per thread: nested holds on one thread count and wait for
    /// nothing; other threads wait.
    static HELD: RefCell<(usize, Option<MutexGuard<'static, ()>>)> =
        const { RefCell::new((0, None)) };
}

/// Held for the life of one [`super::super::FdLock`]. Not `Send`: the lock
/// belongs to the thread that took it (never hold it across an `.await`).
pub(in crate::sealed::platform) struct FdGuard(PhantomData<*const ()>);

/// Takes the process-wide lock (`FD_LOCK`).
pub(in crate::sealed::platform) fn fd_lock() -> FdGuard {
    HELD.with(|held| {
        let mut held = held.borrow_mut();
        if held.0 == 0 {
            // No state behind the lock can be left half made: a panic while
            // it was held leaves nothing to repair.
            held.1 = Some(FD_LOCK.lock().unwrap_or_else(PoisonError::into_inner));
        }
        held.0 += 1;
    });
    FdGuard(PhantomData)
}

impl Drop for FdGuard {
    fn drop(&mut self) {
        let _ = HELD.try_with(|held| {
            let mut held = held.borrow_mut();
            held.0 -= 1;
            if held.0 == 0 {
                held.1 = None;
            }
        });
    }
}

fn last_error<T>() -> io::Result<T> {
    Err(io::Error::last_os_error())
}

fn set_cloexec(fd: RawFd) -> io::Result<()> {
    // SAFETY: a scalar fcntl on a descriptor the caller owns.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
        return last_error();
    }
    Ok(())
}

/// Two new descriptors from `make`, owned at once and close-on-exec, made
/// under the lock.
fn new_pair(
    make: impl FnOnce(&mut [libc::c_int; 2]) -> libc::c_int,
) -> io::Result<(OwnedFd, OwnedFd)> {
    let _lock = fd_lock();
    let mut fds = [-1; 2];
    if make(&mut fds) != 0 {
        return last_error();
    }
    // SAFETY: the call above made both descriptors; nothing else owns them.
    let (a, b) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    set_cloexec(a.as_raw_fd())?;
    set_cloexec(b.as_raw_fd())?;
    Ok((a, b))
}

fn socket_pair(kind: libc::c_int) -> io::Result<(OwnedFd, OwnedFd)> {
    // SAFETY: a writable array of two descriptors.
    new_pair(|fds| unsafe { libc::socketpair(libc::AF_UNIX, kind, 0, fds.as_mut_ptr()) })
}

pub(in crate::sealed::platform) fn stream_pair() -> io::Result<(UnixStream, UnixStream)> {
    let (a, b) = socket_pair(libc::SOCK_STREAM)?;
    Ok((a.into(), b.into()))
}

pub(in crate::sealed::platform) fn datagram_pair() -> io::Result<(UnixDatagram, UnixDatagram)> {
    let (a, b) = socket_pair(libc::SOCK_DGRAM)?;
    Ok((a.into(), b.into()))
}

pub(in crate::sealed::platform) fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    // SAFETY: a writable array of two descriptors.
    new_pair(|fds| unsafe { libc::pipe(fds.as_mut_ptr()) })
}

// ---------------------------------------------------------------------------
// Receive
// ---------------------------------------------------------------------------

/// Room for the largest `SCM_RIGHTS` xnu sends: its control data is at most
/// `MCLBYTES` (2048 B), so under 512 descriptors. xnu installs every
/// descriptor of a message before it copies the control data out, and a
/// truncated copy leaves the rest open in this process with no owner: so
/// every message's descriptors must fit, and more than
/// [`MAX_RECEIVED_FDS`] is refused only after all are owned (and closed).
const RIGHTS_BYTES: usize = 512 * size_of::<RawFd>();
// SAFETY: a pure size computation.
const SPACE: usize = unsafe { libc::CMSG_SPACE(RIGHTS_BYTES as libc::c_uint) } as usize;
/// Aligned for `cmsghdr`; one spare word for the kernel's padding.
type Control = [u64; SPACE.div_ceil(size_of::<u64>()) + 1];

/// The socket's receive timeout (`SO_RCVTIMEO`); `None` waits forever.
fn receive_timeout(socket: BorrowedFd<'_>) -> io::Result<Option<Duration>> {
    // SAFETY: zero is a valid timeval; a writable buffer of its size.
    let mut tv: libc::timeval = unsafe { zeroed() };
    let mut len = size_of::<libc::timeval>() as libc::socklen_t;
    // SAFETY: as above.
    if unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            (&raw mut tv).cast(),
            &mut len,
        )
    } != 0
    {
        return last_error();
    }
    let wait = Duration::from_secs(tv.tv_sec.max(0) as u64)
        + Duration::from_micros(tv.tv_usec.max(0) as u64);
    Ok((!wait.is_zero()).then_some(wait))
}

/// Waits, without the lock, until `socket` has a message or ends, at most
/// until `deadline` (`WouldBlock` then, as a receive timeout).
fn wait_readable(socket: BorrowedFd<'_>, deadline: Option<Instant>) -> io::Result<()> {
    loop {
        let timeout = match deadline {
            None => -1,
            Some(at) => {
                let left = at.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                libc::c_int::try_from(left.as_millis().max(1)).unwrap_or(libc::c_int::MAX)
            }
        };
        let mut fd = libc::pollfd {
            fd: socket.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one live pollfd.
        match unsafe { libc::poll(&mut fd, 1, timeout) } {
            n if n > 0 => return Ok(()),
            0 => continue,
            _ => {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::Interrupted {
                    return Err(e);
                }
            }
        }
    }
}

/// One `recvmsg` that does not wait, under the lock: every descriptor it
/// brings is owned at once and made close-on-exec before the lock goes.
fn receive_now(socket: BorrowedFd<'_>, buf: &mut [u8]) -> io::Result<(usize, Vec<OwnedFd>)> {
    let _lock = fd_lock();
    let mut files = Vec::new();
    let mut control: Control = [0; _];
    let mut iov = libc::iovec {
        iov_base: buf.as_mut_ptr().cast(),
        iov_len: buf.len(),
    };
    // SAFETY: zero is an empty msghdr; every buffer is live, exclusively
    // borrowed and of the stated size. Only the kernel makes the cmsgs read.
    let (n, mut bad) = unsafe {
        let mut msg: libc::msghdr = zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = SPACE as libc::socklen_t;
        let n = libc::recvmsg(socket.as_raw_fd(), &mut msg, libc::MSG_DONTWAIT);
        if n < 0 {
            return last_error();
        }
        let mut bad = msg.msg_flags & (libc::MSG_CTRUNC | libc::MSG_TRUNC) != 0;
        // The control bytes the kernel copied out. A truncated header keeps
        // its full `cmsg_len`: read only what is there.
        let end = control.as_ptr().cast::<u8>() as usize
            + (msg.msg_controllen as usize).min(size_of::<Control>());
        let mut hdr = libc::CMSG_FIRSTHDR(&msg);
        while !hdr.is_null() {
            if (*hdr).cmsg_level == libc::SOL_SOCKET && (*hdr).cmsg_type == libc::SCM_RIGHTS {
                let data = libc::CMSG_DATA(hdr).cast::<RawFd>();
                let stated = ((*hdr).cmsg_len as usize).saturating_sub(libc::CMSG_LEN(0) as usize);
                let there = end.saturating_sub(data as usize);
                let bytes = stated.min(there);
                bad |= stated > there;
                for i in 0..bytes / size_of::<RawFd>() {
                    files.push(OwnedFd::from_raw_fd(data.add(i).read_unaligned()));
                }
                bad |= !bytes.is_multiple_of(size_of::<RawFd>());
            } else {
                // No ancillary option is on; still adopt the later rights.
                bad = true;
            }
            hdr = libc::CMSG_NXTHDR(&msg, hdr);
        }
        (n as usize, bad)
    };
    for fd in &files {
        if set_cloexec(fd.as_raw_fd()).is_err() {
            bad = true;
        }
    }
    if bad || files.len() > MAX_RECEIVED_FDS {
        // `files` closes every received descriptor.
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "truncated message, too many descriptors or unexpected ancillary data",
        ));
    }
    Ok((n, files))
}

pub(in crate::sealed::platform) fn recv_fds(
    socket: BorrowedFd<'_>,
    buf: &mut [u8],
) -> io::Result<(usize, Vec<OwnedFd>)> {
    // SAFETY: a scalar fcntl on a borrowed live descriptor.
    let flags = unsafe { libc::fcntl(socket.as_raw_fd(), libc::F_GETFL) };
    if flags < 0 {
        return last_error();
    }
    // A non-blocking socket answers at once (`WouldBlock` too). A blocking
    // one waits without the lock, so a long wait never holds back a spawn.
    if flags & libc::O_NONBLOCK != 0 {
        return receive_now(socket, buf);
    }
    let deadline = receive_timeout(socket)?.map(|wait| Instant::now() + wait);
    loop {
        wait_readable(socket, deadline)?;
        match receive_now(socket, buf) {
            // Another reader took the message first.
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            result => return result,
        }
    }
}

// ---------------------------------------------------------------------------
// Clean spawn
// ---------------------------------------------------------------------------

/// The code directory hash of `pid`'s main image.
fn cdhash(pid: libc::pid_t) -> io::Result<[u8; CDHASH_LEN]> {
    let mut hash = [0u8; CDHASH_LEN];
    // SAFETY: a writable buffer of exactly the size the kernel requires.
    if unsafe { csops(pid, CS_OPS_CDHASH, hash.as_mut_ptr().cast(), hash.len()) } != 0 {
        return last_error();
    }
    Ok(hash)
}

/// The path of this process's main image, as the kernel knows it.
fn own_image() -> io::Result<CString> {
    let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: a writable buffer of the stated size.
    let n =
        unsafe { libc::proc_pidpath(libc::getpid(), path.as_mut_ptr().cast(), path.len() as u32) };
    if n <= 0 {
        return last_error();
    }
    path.truncate(n as usize);
    CString::new(path).map_err(|_| io::Error::other("invalid image path"))
}

fn check(rc: libc::c_int) -> io::Result<()> {
    if rc != 0 {
        return Err(io::Error::from_raw_os_error(rc));
    }
    Ok(())
}

struct FileActions(libc::posix_spawn_file_actions_t);
impl FileActions {
    fn new() -> io::Result<Self> {
        let mut actions = std::ptr::null_mut();
        // SAFETY: initializes the opaque object it is given.
        check(unsafe { libc::posix_spawn_file_actions_init(&mut actions) })?;
        Ok(Self(actions))
    }
}
impl Drop for FileActions {
    fn drop(&mut self) {
        // SAFETY: initialized in `new`, destroyed once.
        unsafe { libc::posix_spawn_file_actions_destroy(&mut self.0) };
    }
}

struct Attributes(libc::posix_spawnattr_t);
impl Attributes {
    fn new() -> io::Result<Self> {
        let mut attr = std::ptr::null_mut();
        // SAFETY: initializes the opaque object it is given.
        check(unsafe { libc::posix_spawnattr_init(&mut attr) })?;
        Ok(Self(attr))
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: initialized in `new`, destroyed once.
        unsafe { libc::posix_spawnattr_destroy(&mut self.0) };
    }
}

pub(in crate::sealed::platform) fn spawn_clean(spawn: Spawn<'_>) -> io::Result<CleanChild> {
    let image = own_image()?;
    // SAFETY: a scalar query.
    let own = cdhash(unsafe { libc::getpid() })?;
    spawn_image(&image, &own, spawn)
}

/// `image` in `spawn`'s mode, suspended; resumed only when its cdhash is
/// `expected`, else killed and reaped. [`spawn_clean`] with this build's
/// own image and cdhash; tests give another.
fn spawn_image(
    image: &CStr,
    expected: &[u8; CDHASH_LEN],
    spawn: Spawn<'_>,
) -> io::Result<CleanChild> {
    let invalid = |what: &str| io::Error::new(io::ErrorKind::InvalidInput, what.to_owned());
    let mut targets: Vec<RawFd> = spawn.keep.iter().map(|&(_, to)| to).collect();
    targets.sort_unstable();
    targets.dedup();
    if spawn.keep.len() > MAX_KEPT
        || targets.len() != spawn.keep.len()
        || spawn
            .keep
            .iter()
            .any(|(fd, to)| fd.as_raw_fd() < 3 || *to < 0)
    {
        return Err(invalid(
            "a kept descriptor must be 3 or more, each to its own number",
        ));
    }
    let arg = |s: &std::ffi::OsStr| {
        CString::new(s.as_bytes()).map_err(|_| invalid("an argument holds a NUL byte"))
    };
    let mut argv = vec![image.to_owned(), arg(spawn.mode)?];
    for a in spawn.args {
        argv.push(arg(a)?);
    }
    let mut argv_ptrs: Vec<*mut libc::c_char> =
        argv.iter().map(|a| a.as_ptr().cast_mut()).collect();
    argv_ptrs.push(std::ptr::null_mut());
    let env = spawn
        .env
        .iter()
        .map(|(name, value)| {
            if name.is_empty() || name.as_bytes().contains(&b'=') {
                return Err(invalid("an environment name is empty or holds `=`"));
            }
            let mut pair = name.as_bytes().to_vec();
            pair.push(b'=');
            pair.extend_from_slice(value.as_bytes());
            CString::new(pair).map_err(|_| invalid("an environment value holds a NUL byte"))
        })
        .collect::<io::Result<Vec<_>>>()?;
    let mut envp: Vec<*mut libc::c_char> = env.iter().map(|e| e.as_ptr().cast_mut()).collect();
    envp.push(std::ptr::null_mut());

    let pid = {
        let _lock = fd_lock();
        // Lift every source above every target first, so no `dup2` in the
        // child overwrites a source that a later pair still needs.
        let high = targets.last().map_or(3, |&to| (to + 1).max(3));
        let lifted = spawn
            .keep
            .iter()
            .map(|(fd, _)| {
                // SAFETY: a scalar fcntl on a borrowed live descriptor.
                let copy = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, high) };
                if copy < 0 {
                    return last_error();
                }
                // SAFETY: a new descriptor that nothing else owns.
                Ok(unsafe { OwnedFd::from_raw_fd(copy) })
            })
            .collect::<io::Result<Vec<_>>>()?;
        let mut actions = FileActions::new()?;
        for (fd, flags) in [
            (0, libc::O_RDONLY),
            (1, libc::O_WRONLY),
            (2, libc::O_WRONLY),
        ] {
            if !targets.contains(&fd) {
                // SAFETY: a static path; the actions object copies it.
                check(unsafe {
                    libc::posix_spawn_file_actions_addopen(
                        &mut actions.0,
                        fd,
                        c"/dev/null".as_ptr(),
                        flags,
                        0,
                    )
                })?;
            }
        }
        for (source, &(_, to)) in lifted.iter().zip(spawn.keep) {
            // SAFETY: live descriptors; the action runs in the child.
            check(unsafe {
                libc::posix_spawn_file_actions_adddup2(&mut actions.0, source.as_raw_fd(), to)
            })?;
            // Explicit: the dup2 target stays open across the exec under
            // `POSIX_SPAWN_CLOEXEC_DEFAULT`.
            // SAFETY: as above.
            check(unsafe { posix_spawn_file_actions_addinherit_np(&mut actions.0, to) })?;
        }
        let mut attr = Attributes::new()?;
        let mut flags = libc::POSIX_SPAWN_CLOEXEC_DEFAULT
            | libc::POSIX_SPAWN_START_SUSPENDED
            | libc::POSIX_SPAWN_SETSIGMASK
            | libc::POSIX_SPAWN_SETSIGDEF;
        if spawn.new_group {
            flags |= libc::POSIX_SPAWN_SETPGROUP;
        }
        // SAFETY: sigsets are plain words; the attribute object is ours.
        unsafe {
            let mut none: libc::sigset_t = 0;
            let mut all: libc::sigset_t = 0;
            libc::sigemptyset(&mut none);
            libc::sigfillset(&mut all);
            libc::sigdelset(&mut all, libc::SIGKILL);
            libc::sigdelset(&mut all, libc::SIGSTOP);
            check(libc::posix_spawnattr_setsigmask(&mut attr.0, &none))?;
            check(libc::posix_spawnattr_setsigdefault(&mut attr.0, &all))?;
            check(libc::posix_spawnattr_setpgroup(&mut attr.0, 0))?;
            check(libc::posix_spawnattr_setflags(
                &mut attr.0,
                flags as libc::c_short,
            ))?;
        }
        let mut pid: libc::pid_t = 0;
        // SAFETY: valid C strings and null-terminated vectors that outlive
        // the call; initialized actions and attributes.
        check(unsafe {
            libc::posix_spawn(
                &mut pid,
                image.as_ptr(),
                &actions.0,
                &attr.0,
                argv_ptrs.as_ptr(),
                envp.as_ptr(),
            )
        })?;
        // `lifted` closes here: the child holds its own copies.
        pid
    };
    // posix_spawn gives a positive pid; else end the child here.
    let mut child = match CleanChild::from_pid(pid as u32) {
        Ok(child) => child,
        Err(e) => {
            // Never a pid of 0 or less: `kill` would signal a group.
            if pid > 0 {
                // SAFETY: scalar calls on our own unreaped child.
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                    libc::waitpid(pid, std::ptr::null_mut(), 0);
                }
            }
            return Err(e);
        }
    };
    let refused = match cdhash(pid) {
        Ok(hash) if hash == *expected => {
            // SAFETY: a scalar signal to our own unreaped, suspended child.
            if unsafe { libc::kill(pid, libc::SIGCONT) } == 0 {
                return Ok(child);
            }
            io::Error::other(format!(
                "sealed child could not be resumed: {}",
                io::Error::last_os_error()
            ))
        }
        Ok(_) => {
            io::Error::other("sealed child is not this build: its code signature (cdhash) differs")
        }
        Err(e) => io::Error::other(format!("sealed child code signature unreadable: {e}")),
    };
    // It never ran an instruction: kill it, then reap it, before the error.
    let _ = child.kill();
    child.wait()?;
    Err(refused)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::fd::AsFd;

    fn cloexec(fd: BorrowedFd<'_>) -> bool {
        // SAFETY: a scalar fcntl on a live descriptor.
        let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) };
        assert!(flags >= 0);
        flags & libc::FD_CLOEXEC != 0
    }

    #[test]
    fn pairs_and_pipes_are_close_on_exec_and_the_lock_is_reentrant() {
        let _outer = fd_lock();
        let _inner = fd_lock();
        let (a, b) = stream_pair().unwrap();
        let (c, d) = datagram_pair().unwrap();
        let (r, w) = pipe().unwrap();
        for fd in [
            a.as_fd(),
            b.as_fd(),
            c.as_fd(),
            d.as_fd(),
            r.as_fd(),
            w.as_fd(),
        ] {
            assert!(cloexec(fd));
        }
        // Another thread waits for the lock while this one holds it.
        let (tx, rx) = std::sync::mpsc::channel();
        let other = std::thread::spawn(move || {
            let _lock = fd_lock();
            tx.send(()).unwrap();
        });
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        drop((_outer, _inner));
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        other.join().unwrap();
    }

    /// One datagram with `fds` as SCM_RIGHTS.
    fn send(socket: &UnixDatagram, data: &[u8], fds: &[RawFd]) {
        let bytes = size_of_val(fds);
        // SAFETY: a pure size computation.
        let space = unsafe { libc::CMSG_SPACE(bytes as libc::c_uint) } as usize;
        let mut control = vec![0u64; space.div_ceil(8)];
        let mut iov = libc::iovec {
            iov_base: data.as_ptr().cast_mut().cast(),
            iov_len: data.len(),
        };
        // SAFETY: live buffers of the stated sizes for one sendmsg.
        let n = unsafe {
            let mut msg: libc::msghdr = zeroed();
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            msg.msg_control = control.as_mut_ptr().cast();
            msg.msg_controllen = space as libc::socklen_t;
            let hdr = libc::CMSG_FIRSTHDR(&msg);
            (*hdr).cmsg_level = libc::SOL_SOCKET;
            (*hdr).cmsg_type = libc::SCM_RIGHTS;
            (*hdr).cmsg_len = libc::CMSG_LEN(bytes as libc::c_uint) as _;
            std::ptr::copy_nonoverlapping(fds.as_ptr(), libc::CMSG_DATA(hdr).cast(), fds.len());
            libc::sendmsg(socket.as_raw_fd(), &msg, 0)
        };
        assert_eq!(n, data.len() as isize, "{}", io::Error::last_os_error());
    }

    #[test]
    fn received_descriptors_are_close_on_exec_and_a_truncated_message_is_refused() {
        let (tx, rx) = datagram_pair().unwrap();
        let (r, w) = std::io::pipe().unwrap();
        send(&tx, b"grants", &[r.as_raw_fd(), w.as_raw_fd()]);
        let mut buf = [0u8; 16];
        let (n, fds) = recv_fds(rx.as_fd(), &mut buf).unwrap();
        assert_eq!(&buf[..n], b"grants");
        assert_eq!(fds.len(), 2);
        assert!(fds.iter().all(|fd| cloexec(fd.as_fd())));
        // The data was cut: refused, and the descriptors it brought close.
        send(&tx, b"too long for the buffer", &[r.as_raw_fd()]);
        let mut small = [0u8; 4];
        let error = recv_fds(rx.as_fd(), &mut small).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        // A receive timeout answers WouldBlock, not a hang.
        rx.set_read_timeout(Some(Duration::from_millis(50)))
            .unwrap();
        let error = recv_fds(rx.as_fd(), &mut buf).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        // A non-blocking socket answers at once.
        rx.set_nonblocking(true).unwrap();
        let error = recv_fds(rx.as_fd(), &mut buf).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        // Its peer gone: an empty message.
        rx.set_nonblocking(false).unwrap();
        drop(tx);
        let (a, b) = stream_pair().unwrap();
        drop(a);
        assert_eq!(recv_fds(b.as_fd(), &mut buf).unwrap().0, 0);
    }

    /// The cdhash of `image` as the file is now: a suspended child that
    /// never runs, read, killed and reaped.
    fn file_cdhash(image: &CStr) -> [u8; CDHASH_LEN] {
        let argv = [image.as_ptr().cast_mut(), std::ptr::null_mut()];
        let envp = [std::ptr::null_mut::<libc::c_char>()];
        let mut attr = Attributes::new().unwrap();
        let mut pid = 0;
        // SAFETY: valid attributes, C strings and vectors for one spawn.
        unsafe {
            check(libc::posix_spawnattr_setflags(
                &mut attr.0,
                (libc::POSIX_SPAWN_START_SUSPENDED | libc::POSIX_SPAWN_CLOEXEC_DEFAULT)
                    as libc::c_short,
            ))
            .unwrap();
            check(libc::posix_spawn(
                &mut pid,
                image.as_ptr(),
                std::ptr::null(),
                &attr.0,
                argv.as_ptr(),
                envp.as_ptr(),
            ))
            .unwrap();
        }
        let hash = cdhash(pid);
        // SAFETY: our own unreaped child.
        unsafe {
            libc::kill(pid, libc::SIGKILL);
            libc::waitpid(pid, std::ptr::null_mut(), 0);
        }
        hash.unwrap()
    }

    /// [`spawn_clean`] with the cdhash of the test binary's file. In the
    /// full suite another test re-signs the test binary in place
    /// (`ensure_macos_entitlements` on `current_exe`), so the file can
    /// differ from this process; [`spawn_clean`] then refuses, closed (see
    /// `a_swapped_image_never_runs`).
    fn spawn_this_file(spawn: Spawn<'_>) -> io::Result<CleanChild> {
        let image = own_image()?;
        spawn_image(&image, &file_cdhash(&image), spawn)
    }

    /// This process's open descriptors (`PROC_PIDLISTFDS`).
    fn open_fds() -> Vec<RawFd> {
        let mut fds = vec![
            libc::proc_fdinfo {
                proc_fd: 0,
                proc_fdtype: 0,
            };
            1024
        ];
        // SAFETY: a writable buffer of the stated size.
        let n = unsafe {
            libc::proc_pidinfo(
                libc::getpid(),
                libc::PROC_PIDLISTFDS,
                0,
                fds.as_mut_ptr().cast(),
                (fds.len() * size_of::<libc::proc_fdinfo>()) as i32,
            )
        };
        fds[..n.max(0) as usize / size_of::<libc::proc_fdinfo>()]
            .iter()
            .map(|f| f.proc_fd)
            .collect()
    }

    /// The child side of the spawn tests: run only as a spawned child (fd 7
    /// is the report pipe), else a no-op.
    #[test]
    #[ignore = "the child of a_clean_spawn_keeps_only_its_descriptors"]
    fn clean_child_probe() {
        // SAFETY: a scalar fcntl.
        if unsafe { libc::fcntl(7, libc::F_GETFD) } < 0 {
            return;
        }
        // SAFETY: fd 7 is the report pipe the parent kept for this child.
        let mut report = unsafe { File::from_raw_fd(7) };
        let listed = open_fds();
        let null = std::fs::metadata("/dev/null").unwrap();
        let stdio_null = (0..3).all(|fd| {
            // SAFETY: zero is a valid stat; a scalar fstat.
            let mut st: libc::stat = unsafe { zeroed() };
            let open = unsafe { libc::fstat(fd, &mut st) } == 0;
            open && std::os::unix::fs::MetadataExt::rdev(&null) == st.st_rdev as u64
        });
        // SAFETY: scalar queries.
        let (group, me) = unsafe { (libc::getpgrp(), libc::getpid()) };
        for &fd in listed.iter().filter(|&&fd| fd > 7) {
            let name = format!("fd{fd}");
            // SAFETY: a listed descriptor of this child and a live buffer.
            let _ = unsafe { libc::write(fd, name.as_ptr().cast(), name.len()) };
        }
        writeln!(
            report,
            "fds={listed:?} env={:?} stdio_null={stdio_null} own_group={}",
            // CoreFoundation sets its one variable at load, in any exec.
            std::env::vars_os()
                .map(|(k, _)| k)
                .filter(|k| k != "__CF_USER_TEXT_ENCODING")
                .collect::<Vec<_>>(),
            group == me
        )
        .unwrap();
    }

    /// The child side of `too_many_descriptors_are_refused_and_none_stays`:
    /// in a clean child (fds 0, 1, 2 and the report on 7), messages with 65
    /// and 200 descriptors are refused, and afterwards the child holds only
    /// what it held before.
    #[test]
    #[ignore = "the child of too_many_descriptors_are_refused_and_none_stays"]
    fn many_rights_probe() {
        // SAFETY: a scalar fcntl.
        if unsafe { libc::fcntl(7, libc::F_GETFD) } < 0 {
            return;
        }
        // SAFETY: fd 7 is the report pipe the parent kept for this child.
        let mut report = unsafe { File::from_raw_fd(7) };
        let (tx, rx) = datagram_pair().unwrap();
        let before = open_fds();
        let mut said = Vec::new();
        for n in [65, 200] {
            let null = File::open("/dev/null").unwrap();
            let fds = vec![null.as_raw_fd(); n];
            send(&tx, b"x", &fds);
            drop(null);
            let mut buf = [0u8; 4];
            let refused = recv_fds(rx.as_fd(), &mut buf).is_err();
            // SAFETY: a scalar fcntl.
            let stdin_open = unsafe { libc::fcntl(0, libc::F_GETFD) } >= 0;
            said.push(format!("{n}:refused={refused},stdin={stdin_open}"));
        }
        let after = open_fds();
        writeln!(report, "{} same_fds={}", said.join(" "), before == after).unwrap();
    }

    #[test]
    fn too_many_descriptors_are_refused_and_none_stays() {
        let (r, w) = pipe().unwrap();
        let args = [
            OsStr::new("--exact"),
            OsStr::new("--ignored"),
            OsStr::new("--test-threads=1"),
        ];
        let child = spawn_this_file(Spawn {
            mode: OsStr::new("sealed::platform::macos::spawn::tests::many_rights_probe"),
            args: &args,
            keep: &[(w.as_fd(), 7)],
            new_group: true,
            env: &[],
        })
        .unwrap();
        drop(w);
        let said = report_of(child, r);
        assert!(
            said.contains("65:refused=true,stdin=true 200:refused=true,stdin=true same_fds=true"),
            "{said}"
        );
    }

    fn report_of(mut child: CleanChild, read: OwnedFd) -> String {
        let mut said = String::new();
        File::from(read).read_to_string(&mut said).unwrap();
        assert!(child.wait().unwrap().success());
        said
    }

    fn probe(keep: &[(BorrowedFd<'_>, RawFd)]) -> CleanChild {
        let args = [
            OsStr::new("--exact"),
            OsStr::new("--ignored"),
            OsStr::new("--test-threads=1"),
        ];
        spawn_this_file(Spawn {
            mode: OsStr::new("sealed::platform::macos::spawn::tests::clean_child_probe"),
            args: &args,
            keep,
            new_group: true,
            env: &[],
        })
        .unwrap()
    }

    #[test]
    fn a_clean_spawn_keeps_only_its_descriptors() {
        let (r, w) = pipe().unwrap();
        // A descriptor that is not close-on-exec: CLOEXEC_DEFAULT keeps it out.
        // SAFETY: a scalar dup.
        let decoy = unsafe { OwnedFd::from_raw_fd(libc::dup(r.as_raw_fd())) };
        assert!(!cloexec(decoy.as_fd()));
        let child = probe(&[(w.as_fd(), 7)]);
        drop(w);
        let said = report_of(child, r);
        assert!(
            said.contains("fds=[0, 1, 2, 7] env=[] stdio_null=true own_group=true"),
            "{said}"
        );
    }

    /// Each source is the other's target: each target still gets its own
    /// source (the sources are lifted above every target first).
    #[test]
    fn crossed_descriptors_reach_their_own_numbers() {
        let (report, report_w) = pipe().unwrap();
        let (r1, w1) = pipe().unwrap();
        let (r2, w2) = pipe().unwrap();
        let high = |fd: &OwnedFd| {
            // SAFETY: a scalar fcntl; the copy is ours.
            unsafe { OwnedFd::from_raw_fd(libc::fcntl(fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 200)) }
        };
        let (a, b) = (high(&w1), high(&w2));
        drop((w1, w2));
        let (an, bn) = (a.as_raw_fd(), b.as_raw_fd());
        let child = probe(&[(report_w.as_fd(), 7), (a.as_fd(), bn), (b.as_fd(), an)]);
        drop((report_w, a, b));
        let said = report_of(child, report);
        assert!(
            said.contains(&format!("fds=[0, 1, 2, 7, {an}, {bn}]")),
            "{said}"
        );
        let read = |r: OwnedFd| {
            let mut s = String::new();
            File::from(r).read_to_string(&mut s).unwrap();
            s
        };
        assert_eq!(read(r1), format!("fd{bn}"));
        assert_eq!(read(r2), format!("fd{an}"));
    }

    fn decoy_fd() -> BorrowedFd<'static> {
        // SAFETY: fd 0 lives for the whole test process.
        unsafe { BorrowedFd::borrow_raw(0) }
    }

    #[test]
    fn a_bad_keep_list_is_refused_before_any_spawn() {
        let (_r, w) = pipe().unwrap();
        let spawn = |keep: &[(BorrowedFd<'_>, RawFd)]| {
            spawn_clean(Spawn {
                mode: OsStr::new("--exact"),
                args: &[],
                keep,
                new_group: false,
                env: &[],
            })
            .unwrap_err()
            .kind()
        };
        assert_eq!(
            spawn(&[(w.as_fd(), 7), (w.as_fd(), 7)]),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(spawn(&[(decoy_fd(), 7)]), io::ErrorKind::InvalidInput);
        assert_eq!(spawn(&[(w.as_fd(), -1)]), io::ErrorKind::InvalidInput);
    }

    /// A suspended child whose parent dies before the resume ends: its own
    /// group is orphaned with a stopped member, so the kernel sends `SIGHUP`
    /// then `SIGCONT` (the `spawn_clean` attributes: own group, default
    /// signal actions, empty mask). The middle process stands for a boot
    /// owner killed between the spawn and the cdhash check.
    #[test]
    fn a_suspended_orphan_ends() {
        let mut attr = Attributes::new().unwrap();
        let image = c"/bin/sleep";
        let argv = [
            image.as_ptr().cast_mut(),
            c"30".as_ptr().cast_mut(),
            std::ptr::null_mut(),
        ];
        let envp = [std::ptr::null_mut::<libc::c_char>()];
        // SAFETY: valid attributes and signal sets for one spawn.
        unsafe {
            let mut none: libc::sigset_t = std::mem::zeroed();
            let mut all: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut none);
            libc::sigfillset(&mut all);
            check(libc::posix_spawnattr_setsigmask(&mut attr.0, &none)).unwrap();
            check(libc::posix_spawnattr_setsigdefault(&mut attr.0, &all)).unwrap();
            check(libc::posix_spawnattr_setpgroup(&mut attr.0, 0)).unwrap();
            check(libc::posix_spawnattr_setflags(
                &mut attr.0,
                (libc::POSIX_SPAWN_START_SUSPENDED
                    | libc::POSIX_SPAWN_CLOEXEC_DEFAULT
                    | libc::POSIX_SPAWN_SETSIGMASK
                    | libc::POSIX_SPAWN_SETSIGDEF
                    | libc::POSIX_SPAWN_SETPGROUP) as libc::c_short,
            ))
            .unwrap();
        }
        let (r, w) = std::io::pipe().unwrap();
        // SAFETY: the child makes raw calls only (everything is made before
        // the fork), then `_exit`s.
        let middle = unsafe { libc::fork() };
        assert!(middle >= 0);
        if middle == 0 {
            let mut pid = 0;
            // SAFETY: as above.
            unsafe {
                let rc = libc::posix_spawn(
                    &mut pid,
                    image.as_ptr(),
                    std::ptr::null(),
                    &attr.0,
                    argv.as_ptr(),
                    envp.as_ptr(),
                );
                let bytes = if rc == 0 { pid } else { -1 }.to_ne_bytes();
                libc::write(w.as_raw_fd(), bytes.as_ptr().cast(), bytes.len());
                libc::_exit(0);
            }
        }
        drop(w);
        let mut bytes = [0u8; 4];
        (&r).read_exact(&mut bytes).unwrap();
        let orphan = libc::pid_t::from_ne_bytes(bytes);
        assert!(orphan > 0);
        // SAFETY: our own child.
        assert_eq!(
            unsafe { libc::waitpid(middle, std::ptr::null_mut(), 0) },
            middle
        );
        let started = std::time::Instant::now();
        // SAFETY: a probe with signal 0; launchd reaps the orphan.
        while unsafe { libc::kill(orphan, 0) } == 0 {
            if started.elapsed() > std::time::Duration::from_secs(10) {
                // SAFETY: as above; no stopped process stays behind a failure.
                unsafe { libc::kill(orphan, libc::SIGKILL) };
                panic!("the suspended orphan {orphan} still lives");
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    /// P37: another image at the spawn path is caught by its cdhash and
    /// killed before its first instruction: the shell never writes.
    #[test]
    fn a_swapped_image_never_runs() {
        // SAFETY: a scalar query.
        let own = cdhash(unsafe { libc::getpid() }).unwrap();
        let (r, w) = pipe().unwrap();
        let args = [OsStr::new("echo ran >&7")];
        let started = Instant::now();
        let error = spawn_image(
            c"/bin/sh",
            &own,
            Spawn {
                mode: OsStr::new("-c"),
                args: &args,
                keep: &[(w.as_fd(), 7)],
                new_group: true,
                env: &[],
            },
        )
        .unwrap_err();
        drop(w);
        assert!(error.to_string().contains("cdhash"), "{error}");
        let mut said = Vec::new();
        File::from(r).read_to_end(&mut said).unwrap();
        assert!(said.is_empty(), "the swapped image ran: {said:?}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
