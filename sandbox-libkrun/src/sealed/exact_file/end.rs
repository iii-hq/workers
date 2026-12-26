//! macOS (R8): the positive proof of an orderly end of the exact lanes, in
//! place of Linux's drain witness. After the VMM's reap (or a refusal
//! before any VMM), the trusted boot owner writes one END frame on its own
//! copy of the control lane. It cannot when the VMM shut the lanes (its
//! `break_off`): the write fails, as Linux's witness is not written then.
//! The owner marks the proof, answers with an ACK, and takes nothing more.
//! The boot owner closes its copy only after the ACK, so the lanes end only
//! after the proof is set. A lane that ends without it is a loss, whenever
//! the boot owner exits.
//!
//! The VMM knows the generation, so a VMM that runs can write the same
//! END: it claims its own orderly end. That is no more than on Linux, where
//! a VMM that ends without shutting the lanes gets the witness. A broken
//! frame before it, or any byte after it, is still a loss.
//!
//! The END frame is a request frame (88 bytes): the generation, then
//! sequence 0 (requests start at 1), `END_OP`, and zeros. The ACK is a
//! reply frame (56 bytes): the generation, sequence 0, status 0, `END_ACK`.
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

pub(super) const END_OP: u64 = 0x4546_4d31_454e_4421; // "!DNE1MFE"
pub(super) const END_ACK: u64 = 0x4546_4d31_4143_4b21; // "!KCA1MFE"

/// How long the boot owner waits for the owner's ACK: the owner first
/// answers every request the VMM left queued.
const ACK_WAIT: Duration = Duration::from_secs(5);

pub(super) fn end_frame(g: &[u8; 32]) -> [u8; 88] {
    let mut frame = [0; 88];
    frame[..32].copy_from_slice(g);
    frame[40..48].copy_from_slice(&END_OP.to_le_bytes());
    frame
}

pub(super) fn ack_frame(g: &[u8; 32]) -> [u8; 56] {
    let mut frame = [0; 56];
    frame[..32].copy_from_slice(g);
    frame[48..].copy_from_slice(&END_ACK.to_le_bytes());
    frame
}

/// The boot owner's side: END on `control`, then the owner's ACK, read
/// past whatever replies and bytes the VMM left unread. `true` only with
/// the ACK. Blocking (at most `ACK_WAIT`). Close the lanes after it.
#[cfg_attr(not(sealed_hvf), allow(dead_code, reason = "the boot owner is macOS"))]
pub(crate) fn prove(g: &[u8; 32], (control, bytes): &(UnixStream, UnixStream)) -> bool {
    let open = |s| matches!(shut(s), Ok(false));
    open(control)
        && open(bytes)
        && write_end(g, control).is_ok()
        && wait_ack(g, control, bytes).unwrap_or(false)
}

/// Whether either side of this end of a lane is shut. The VMM is reaped,
/// so only the owner can change it now (a revoke: no proof needed then).
fn shut(s: &UnixStream) -> io::Result<bool> {
    let fd = s.as_raw_fd();
    let on: libc::c_int = 1;
    // SAFETY: a live socket and an int option of its size. A socket shut
    // both ways refuses it (EINVAL).
    if unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_NOSIGPIPE,
            (&raw const on).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        )
    } != 0
    {
        return Ok(true);
    }
    // The write side: an empty send still fails with EPIPE once shut.
    // SAFETY: a live socket; zero bytes from a valid pointer.
    if unsafe { libc::send(fd, [0u8; 1].as_ptr().cast(), 0, libc::MSG_DONTWAIT) } != 0 {
        return Ok(true);
    }
    // The read side: a shut one reads its end at once (macOS drops what
    // was queued). Payload, or nothing yet, is open.
    let mut byte = 0u8;
    // SAFETY: one writable byte.
    let n = unsafe {
        libc::recv(
            fd,
            (&raw mut byte).cast(),
            1,
            libc::MSG_PEEK | libc::MSG_DONTWAIT,
        )
    };
    match n {
        0 => Ok(true),
        1.. => Ok(false),
        _ => {
            let e = io::Error::last_os_error();
            Ok(e.kind() != io::ErrorKind::WouldBlock)
        }
    }
}

fn write_end(g: &[u8; 32], control: &UnixStream) -> io::Result<()> {
    control.set_write_timeout(Some(ACK_WAIT))?;
    (&*control).write_all(&end_frame(g))
}

fn wait_ack(g: &[u8; 32], control: &UnixStream, bytes: &UnixStream) -> io::Result<bool> {
    let ack = ack_frame(g);
    let deadline = Instant::now() + ACK_WAIT;
    // The last 55 bytes seen, then the new ones: the ACK may span reads.
    let mut seen: Vec<u8> = Vec::with_capacity(64 << 10);
    let mut buf = vec![0; 64 << 10];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(false);
        }
        let mut fds = [control, bytes].map(|s| libc::pollfd {
            fd: s.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        });
        // SAFETY: both sockets and the poll array stay live across poll.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, left.as_millis().max(1) as i32) };
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        // The byte lane: read payload the VMM never took; drop it, so the
        // owner's writes do not block before it reaches END.
        if fds[1].revents != 0 && read_some(bytes, &mut buf)? == Some(0) {
            return Ok(false);
        }
        if fds[0].revents != 0 {
            let got = match read_some(control, &mut buf)? {
                Some(0) => return Ok(false),
                Some(n) => n,
                None => continue,
            };
            seen.extend_from_slice(&buf[..got]);
            if seen.windows(ack.len()).any(|w| w == ack) {
                return Ok(true);
            }
            let keep = seen.len().min(ack.len() - 1);
            seen.drain(..seen.len() - keep);
        }
    }
}

/// One read; `None` when nothing came after all (`poll` woke early).
fn read_some(mut s: &UnixStream, buf: &mut [u8]) -> io::Result<Option<usize>> {
    s.set_read_timeout(Some(Duration::from_millis(100)))?;
    match s.read(buf) {
        Ok(n) => Ok(Some(n)),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests;
