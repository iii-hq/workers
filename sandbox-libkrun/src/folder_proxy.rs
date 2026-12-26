// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The folder proxy (`__folder-proxy`, R7 rev 3): one confined process per
//! sealed run serves every granted host folder over one TreeFs stream
//! (`iii_filesystem::tree_proto`). It holds the pinned roots; the VMM and
//! the jail hold only the stream. Nothing of a folder's content is kept in
//! memory: every operation re-walks the real directory with `openat2`
//! (`RESOLVE_BENEATH | NO_SYMLINKS | NO_XDEV | NO_MAGICLINKS`; macOS, R8:
//! one `openat` per name, `sys/macos.rs`).
//!
//! Start (fd 0, a Unix stream from the manager): one `ProxyStart` frame
//! (u32 LE length, JSON; no fds), then `ceil(N / FDS_PER_MESSAGE)` messages,
//! each the one data byte `ROOTS_BYTE` with at most `FDS_PER_MESSAGE` root
//! fds, in folder order. Read the frame with exact-size reads: a read that
//! takes a `ROOTS_BYTE` drops its fds. fd 1 is the TreeFs stream; fd 2 is
//! the manager's stderr. No environment; no_new_privs; own process group.
//! Confinement: Landlock and seccomp (Linux, `confine.rs`), Seatbelt
//! (macOS, `confine_macos.rs`).
//! After the roots check, the proxy writes `K` on fd 0 (ready). An `R` byte
//! or a hang-up on fd 0 revokes: no new op starts (the queued ones are
//! dropped unanswered), the ops already started end, every handle closes,
//! and the process exits 0 (the drain receipt). Any other end of the stream
//! drains the same way. Exit 0 also when the view closed the stream (EOF,
//! also inside a frame, or ECONNRESET from a VMM that exits with replies
//! unread); exit 3 when the proxy ended the stream itself or the view sent
//! ABORT (rev 3.5; `serve::End`). A start failure exits 1.

#[cfg(target_os = "linux")]
mod confine; // C
#[cfg(target_os = "macos")]
mod confine_macos; // C2 (R8)
#[cfg(sealed_hvf)]
pub(crate) use confine_macos::apply_for_check as apply_profile_for_check;
mod read; // C
mod serve; // C
mod start; // C
mod sys; // C
mod tree; // C
mod write; // D

use crate::wire::SealRun;
use serde::{Deserialize, Serialize};
use std::io::{self, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::time::Duration;

/// The hidden CLI mode the manager spawns for the proxy (`main.rs` matches
/// the same text).
// Unit tests spawn a fake proxy instead. R8: the macOS manager side lands
// with the sealed start (A, D); G3 removes `target_os = "macos"`.
#[cfg_attr(any(test, target_os = "macos"), allow(dead_code))]
pub(crate) const MODE: &str = "__folder-proxy";
/// Below the kernel's SCM_MAX_FD (253).
#[cfg(target_os = "linux")]
pub(crate) const FDS_PER_MESSAGE: usize = 250;
/// macOS (R8): the sealed descriptor batch of the platform facade, well
/// inside what one XNU `SCM_RIGHTS` message carries.
#[cfg(target_os = "macos")]
pub(crate) const FDS_PER_MESSAGE: usize = crate::sealed::platform::MAX_RECEIVED_FDS;
/// The data byte of each message that carries root fds.
pub(crate) const ROOTS_BYTE: u8 = b'F';
/// Control bytes: the proxy is ready; the manager revokes.
pub(crate) const READY: u8 = b'K';
/// The manager sends it; here any byte or EOF on fd 0 revokes.
#[cfg_attr(sealed_hvf, allow(dead_code))] // R8: the macOS manager side lands with D.
pub(crate) const REVOKE: u8 = b'R';
/// Metadata only: nodes the worker holds. Not a limit on folder contents.
pub(crate) const MAX_NODES: usize = 1 << 20;
/// The start frame and every root message must arrive within this time.
const START_LIMIT: Duration = Duration::from_secs(10);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProxyStart {
    pub(crate) run: SealRun,
    /// In plan order; folder `j` is `TOP`'s entry `"{j}"`.
    pub(crate) folders: Vec<ProxyRoot>,
    /// `(dev, ino)` of objects that stay hidden at any depth (iii state).
    pub(crate) reserved: Vec<(u64, u64)>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProxyRoot {
    pub(crate) read_only: bool,
    /// The admitted pin's identity; the received fd must match it.
    pub(crate) device: u64,
    pub(crate) inode: u64,
}

/// The `__folder-proxy` entry: fd 0 control, fd 1 the TreeFs stream.
/// Returns the exit code (`serve::End::code`). A start failure writes one
/// short line on fd 2 (never folder content).
pub(crate) fn run_inherited() -> io::Result<i32> {
    let take = |fd| -> io::Result<UnixStream> {
        // SAFETY: fresh exec; the manager placed fds 0 and 1 for this mode
        // and nothing else in this process owns them.
        let file = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) });
        if !file.metadata()?.file_type().is_socket() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "folder proxy: fds 0 and 1 must be sockets",
            ));
        }
        Ok(UnixStream::from(OwnedFd::from(file)))
    };
    // Every op sets the mode it creates; umask 0 lets mkdir give it, so no
    // chmod drops the set-group-ID a directory inherits (`write::mkdir`).
    // SAFETY: umask only sets this process's creation mask.
    unsafe { libc::umask(0) };
    let result = take(0).and_then(|control| run(control, take(1)?));
    if let Err(e) = &result {
        let _ = writeln!(io::stderr(), "iii folder proxy: {e}");
    }
    result.map(serve::End::code)
}

/// Start, confine, report `READY`, serve until the stream ends, drain.
pub(crate) fn run(control: UnixStream, stream: UnixStream) -> io::Result<serve::End> {
    control.set_read_timeout(Some(START_LIMIT))?;
    // Before the roots arrive: a soft limit below their count makes
    // recvmsg cut the fds (MSG_CTRUNC).
    start::raise_nofile()?;
    let start = start::read_start(&control)?;
    let roots = start::receive_roots(&control, start.folders.len())?;
    let roots = start::check_roots(&start, roots)?;
    control.set_read_timeout(None)?;
    #[cfg(target_os = "linux")]
    confine::landlock(&roots)?;
    // macOS: Seatbelt now, for the whole process and every thread it starts
    // later. Its path rules come from the pinned roots, before it applies.
    #[cfg(target_os = "macos")]
    confine_macos::confine(&confine_macos::paths(&roots)?)?;
    let reserved = start.reserved.iter().copied().collect();
    let tree = tree::Tree::new(roots, reserved, MAX_NODES).map_err(io::Error::from_raw_os_error)?;
    let server = serve::Server::start(Arc::new(tree), stream, control.try_clone()?)?;
    #[cfg(target_os = "linux")]
    confine::seccomp()?;
    (&control).write_all(&[READY])?;
    server.run()
}

// Linux: a FUSE mount, and the child's Landlock and seccomp.
#[cfg(all(test, target_os = "linux"))]
mod kernel_tests; // D
#[cfg(all(test, target_os = "linux"))]
mod tests;
/// The in-process proxy of the tests: `(view stream, manager, server)`.
/// Its users: the jail (Linux) and the macOS VM test.
#[cfg(all(test, any(target_os = "linux", feature = "integration-vm")))]
pub(crate) use serve::tests::test_proxy;
#[cfg(test)]
mod view_tests;
