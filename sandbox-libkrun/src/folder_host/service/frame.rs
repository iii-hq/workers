// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use serde::{Serialize, de::DeserializeOwned};
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

const MAGIC: [u8; 4] = *b"FHR1";
const LIMIT: usize = 4096;
/// F12b: the one start request of a private manager (every mode). Other
/// frames keep `LIMIT`.
pub(in crate::folder_host) const REQUEST_LIMIT: usize = 1 << 20;

pub(in crate::folder_host) fn remaining(end: Instant) -> io::Result<Duration> {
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

pub(in crate::folder_host) fn expect(s: &UnixStream, byte: u8, end: Instant) -> io::Result<()> {
    let mut got = [0];
    read_bytes(s, &mut got, end)?;
    if got != [byte] {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "wrong lease phase",
        ));
    }
    Ok(())
}

pub(in crate::folder_host) fn write_bytes(
    mut s: &UnixStream,
    mut bytes: &[u8],
    end: Instant,
) -> io::Result<()> {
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

pub(in crate::folder_host) fn read<T: DeserializeOwned>(
    s: &UnixStream,
    end: Instant,
) -> io::Result<T> {
    read_within(s, end, LIMIT)
}

/// The start request of a private manager: one frame of at most
/// `REQUEST_LIMIT` bytes.
pub(in crate::folder_host) fn read_request<T: DeserializeOwned>(
    s: &UnixStream,
    end: Instant,
) -> io::Result<T> {
    read_within(s, end, REQUEST_LIMIT)
}

/// One frame of at most `limit` bytes. A larger header is refused before
/// any byte of its body is read.
fn read_within<T: DeserializeOwned>(s: &UnixStream, end: Instant, limit: usize) -> io::Result<T> {
    let mut head = [0; 8];
    read_bytes(s, &mut head, end)?;
    let len = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as usize;
    if head[..4] != MAGIC || !(1..=limit).contains(&len) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid folder frame",
        ));
    }
    let mut data = vec![0; len];
    read_bytes(s, &mut data, end)?;
    serde_json::from_slice(&data).map_err(|_| io::ErrorKind::InvalidData.into())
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
        expect(&rx, b'A', end).unwrap();
    }

    /// A start request of 1 MiB is read whole; one byte more, or any frame
    /// past 4096 bytes on the ordinary reader, is refused from the header.
    #[test]
    fn the_start_request_alone_may_reach_one_mebibyte() {
        let end = || Instant::now() + Duration::from_secs(5);
        let text = |len: usize| "a".repeat(len - 2);
        let (tx, rx) = UnixStream::pair().unwrap();
        let writer = std::thread::spawn(move || {
            let body = serde_json::to_vec(&text(REQUEST_LIMIT)).unwrap();
            let mut tx = &tx;
            tx.write_all(b"FHR1").unwrap();
            tx.write_all(&(body.len() as u32).to_be_bytes()).unwrap();
            tx.write_all(&body).unwrap();
        });
        assert_eq!(
            read_request::<String>(&rx, end()).unwrap().len(),
            REQUEST_LIMIT - 2
        );
        writer.join().unwrap();
        for (len, request) in [(REQUEST_LIMIT + 1, true), (LIMIT + 1, false)] {
            let (mut tx, rx) = UnixStream::pair().unwrap();
            tx.write_all(b"FHR1").unwrap();
            tx.write_all(&(len as u32).to_be_bytes()).unwrap();
            let got = if request {
                read_request::<String>(&rx, end())
            } else {
                read::<String>(&rx, end())
            };
            assert_eq!(got.unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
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
