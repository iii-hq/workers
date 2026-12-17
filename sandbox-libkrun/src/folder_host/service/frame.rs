// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use serde::{Serialize, de::DeserializeOwned};
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

const MAGIC: [u8; 4] = *b"FHR1";
/// The bound of every fixed-shape frame.
pub(in crate::folder_host) const LIMIT: usize = 4096;
/// A derived-bound body is read in pieces of this size, as it arrives.
const PIECE: usize = 64 << 10;

fn remaining(end: Instant) -> io::Result<Duration> {
    end.checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
        .ok_or_else(|| io::ErrorKind::TimedOut.into())
}

fn read_bytes(mut s: &UnixStream, mut out: &mut [u8], end: Instant) -> io::Result<()> {
    while !out.is_empty() {
        s.set_read_timeout(Some(remaining(end)?))?;
        match s.read(out) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => out = &mut out[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn write_bytes(mut s: &UnixStream, mut bytes: &[u8], end: Instant) -> io::Result<()> {
    while !bytes.is_empty() {
        s.set_write_timeout(Some(remaining(end)?))?;
        match s.write(bytes) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => bytes = &bytes[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn invalid_frame() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid folder frame")
}

/// The body length of the next frame.
fn header(s: &UnixStream, end: Instant) -> io::Result<usize> {
    let mut head = [0; 8];
    read_bytes(s, &mut head, end)?;
    let len = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as usize;
    if head[..4] != MAGIC || len == 0 {
        return Err(invalid_frame());
    }
    Ok(len)
}

pub(in crate::folder_host) fn read<T: DeserializeOwned>(
    s: &UnixStream,
    end: Instant,
) -> io::Result<T> {
    let len = header(s, end)?;
    if len > LIMIT {
        return Err(invalid_frame());
    }
    let mut data = vec![0; len];
    read_bytes(s, &mut data, end)?;
    serde_json::from_slice(&data).map_err(|_| io::ErrorKind::InvalidData.into())
}

/// One frame with no fixed cap (R2): its bound is derived from its own
/// content, `bound(&value)` bytes at most. The header alone is checked
/// against `ceiling` before any body byte is read. The body grows only as its
/// bytes arrive before `end`, never from the header alone.
pub(in crate::folder_host) fn read_derived<T: DeserializeOwned>(
    s: &UnixStream,
    end: Instant,
    ceiling: usize,
    bound: impl FnOnce(&T) -> usize,
) -> io::Result<T> {
    let len = header(s, end)?;
    if len > ceiling {
        return Err(invalid_frame());
    }
    let mut data = Vec::new();
    while data.len() < len {
        let at = data.len();
        data.resize(at + (len - at).min(PIECE), 0);
        read_bytes(s, &mut data[at..], end)?;
    }
    let value = serde_json::from_slice(&data).map_err(|_| invalid_frame())?;
    if len > bound(&value) {
        return Err(invalid_frame());
    }
    Ok(value)
}

pub(in crate::folder_host) fn write<T: Serialize>(
    s: &UnixStream,
    value: &T,
    end: Instant,
) -> io::Result<()> {
    let mut storage = [0u8; 8 + LIMIT];
    let mut body = io::Cursor::new(&mut storage[8..]);
    serde_json::to_writer(&mut body, value).map_err(io::Error::other)?;
    let len = body.position() as usize;
    storage[..4].copy_from_slice(&MAGIC);
    storage[4..8].copy_from_slice(&(len as u32).to_be_bytes());
    write_bytes(s, &storage[..8 + len], end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragmented_frame_leaves_the_next_phase_unconsumed() {
        let (mut tx, rx) = UnixStream::pair().unwrap();
        let end = Instant::now() + Duration::from_secs(1);
        for byte in b"FHR1\0\0\0\x0242A" {
            tx.write_all(&[*byte]).unwrap();
        }
        assert_eq!(read::<usize>(&rx, end).unwrap(), 42);
        let mut next = [0];
        read_bytes(&rx, &mut next, end).unwrap();
        assert_eq!(&next, b"A");
    }

    fn send_frame(body: &[u8]) -> UnixStream {
        let (tx, rx) = UnixStream::pair().unwrap();
        let body = body.to_vec();
        std::thread::spawn(move || {
            let mut tx = &tx;
            tx.write_all(b"FHR1").unwrap();
            tx.write_all(&(body.len() as u32).to_be_bytes()).unwrap();
            tx.write_all(&body).unwrap();
        });
        rx
    }

    /// A derived frame has no fixed cap: 1 MiB and more is read whole when its
    /// content allows that size, and refused when it does not.
    #[test]
    fn a_derived_frame_is_bounded_by_its_content() {
        let end = || Instant::now() + Duration::from_secs(5);
        let body = serde_json::to_vec(&vec![7u8; 1 << 20]).unwrap();
        let len = body.len();
        let got: Vec<u8> =
            read_derived(&send_frame(&body), end(), len, |v: &Vec<u8>| 3 * v.len()).unwrap();
        assert_eq!(got.len(), 1 << 20);
        let refused = read_derived(&send_frame(&body), end(), len, |_: &Vec<u8>| len - 1);
        assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::InvalidData);
        // The fixed reader still refuses the same frame from its header.
        let fixed = read::<Vec<u8>>(&send_frame(&body), end());
        assert_eq!(fixed.unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    /// A header that claims 4 GiB allocates nothing up front: the reader
    /// times out on the missing bytes.
    #[test]
    fn a_large_header_without_its_body_times_out() {
        let (mut tx, rx) = UnixStream::pair().unwrap();
        tx.write_all(b"FHR1\xff\xff\xff\xff{}").unwrap();
        let end = Instant::now() + Duration::from_millis(200);
        let got = read_derived::<serde_json::Value>(&rx, end, usize::MAX, |_| usize::MAX);
        assert!(matches!(
            got.unwrap_err().kind(),
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
        ));
    }

    /// A header past the ceiling is refused at once, before its body.
    #[test]
    fn a_header_past_the_ceiling_is_refused_before_its_body() {
        let (mut tx, rx) = UnixStream::pair().unwrap();
        tx.write_all(b"FHR1\0\x01\0\0").unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        let started = Instant::now();
        let got = read_derived::<serde_json::Value>(&rx, end, (1 << 16) - 1, |_| usize::MAX);
        assert_eq!(got.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn rejects_wrong_version_oversize_and_expired_frame_without_waiting_for_body() {
        for header in [b"FHR2\0\0\0\x01", b"FHR1\0\0\x10\x01"] {
            let (mut tx, rx) = UnixStream::pair().unwrap();
            tx.write_all(header).unwrap();
            let end = Instant::now() + Duration::from_secs(1);
            assert_eq!(
                read::<u8>(&rx, end).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
            assert_eq!(
                read::<u8>(&rx, Instant::now()).unwrap_err().kind(),
                io::ErrorKind::TimedOut
            );
        }
    }
}
