// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Separate from the file grant lane: exactly one filtered connected endpoint.
//! The trusted manager retains authorization and revocation; no backing inode,
//! project directory, issuer control or access-mode choice is carried here.

use super::{MAX_BYTES, invalid, packet};
use crate::folder_host::client::ConfirmedRead;
use crate::folder_host::service::check_view_socket;
use crate::wire::{SealRun, WorkerMount, validate_mounts};
use serde::{Deserialize, Serialize};
use std::io::{self, Cursor};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::time::Duration;

const MAGIC: &[u8; 4] = b"FRV1";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    run: SealRun,
    guest_path: String,
}

pub(crate) struct ReadView {
    guest_path: String,
    endpoint: UnixStream,
}

impl ReadView {
    pub(crate) fn into_parts(self) -> (String, UnixStream) {
        (self.guest_path, self.endpoint)
    }
}

fn check_target(path: &str) -> io::Result<()> {
    // The mount contract owns lexical validation. No host name is transported.
    validate_mounts(&[WorkerMount {
        host_path: "/".into(),
        guest_path: path.into(),
        read_only: true,
    }])
    .map_err(|_| invalid("invalid read-view destination"))?;
    if path.as_bytes().contains(&0) || path == "/mnt" || path.starts_with("/mnt/") {
        return Err(invalid("reserved read-view destination"));
    }
    Ok(())
}

pub(crate) fn send(
    socket: UnixDatagram,
    run: &SealRun,
    guest_path: &str,
    lease: &ConfirmedRead,
) -> io::Result<()> {
    send_endpoint(socket, run, guest_path, lease.endpoint_for(run)?)
}

fn send_endpoint(
    socket: UnixDatagram,
    run: &SealRun,
    guest_path: &str,
    view: &UnixStream,
) -> io::Result<()> {
    check_target(guest_path)?;
    let mut data = vec![0; MAX_BYTES];
    data[..4].copy_from_slice(MAGIC);
    let mut out = Cursor::new(&mut data[4..]);
    serde_json::to_writer(
        &mut out,
        &Manifest {
            run: run.clone(),
            guest_path: guest_path.into(),
        },
    )
    .map_err(|_| invalid("read-view packet exceeds budget"))?;
    let len = 4 + out.position() as usize;
    packet::send(&socket, &data[..len], &[view.as_raw_fd()])
}

pub(crate) fn receive(
    socket: UnixDatagram,
    run: &SealRun,
    guest_path: &str,
) -> io::Result<ReadView> {
    check_target(guest_path)?;
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut data = vec![0; MAX_BYTES];
    let (len, files) = packet::receive(&socket, &mut data)?;
    let [file] = <[_; 1]>::try_from(files).map_err(|_| invalid("expected one read-view socket"))?;
    if len <= 4 || &data[..4] != MAGIC {
        return Err(invalid("invalid read-view packet"));
    }
    let manifest: Manifest =
        serde_json::from_slice(&data[4..len]).map_err(|_| invalid("invalid read-view manifest"))?;
    if &manifest.run != run || manifest.guest_path != guest_path {
        return Err(invalid("unexpected read-view identity"));
    }
    let endpoint = UnixStream::from(OwnedFd::from(file));
    check_view_socket(&endpoint)?;
    Ok(ReadView {
        guest_path: manifest.guest_path,
        endpoint,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    fn run(n: u64) -> SealRun {
        SealRun {
            vm_id: "test".into(),
            instance: n.try_into().unwrap(),
            seal_id: "a".repeat(32).try_into().unwrap(),
        }
    }
    #[test]
    fn carries_only_a_live_endpoint_for_the_expected_run_and_target() {
        let (p, c) = UnixDatagram::pair().unwrap();
        let (mut host, view) = UnixStream::pair().unwrap();
        send_endpoint(p, &run(1), "/notas", &view).unwrap();
        drop(view);
        let (path, mut reader) = receive(c, &run(1), "/notas").unwrap().into_parts();
        assert_eq!(path, "/notas");
        host.write_all(b"note").unwrap();
        let mut bytes = [0; 4];
        reader.read_exact(&mut bytes).unwrap();
        assert_eq!(&bytes, b"note");
        for (r, target) in [(run(2), "/notas"), (run(1), "/other")] {
            let (p, c) = UnixDatagram::pair().unwrap();
            send_endpoint(p, &run(1), "/notas", &reader).unwrap();
            assert!(receive(c, &r, target).is_err());
        }
    }
    #[test]
    fn file_grant_packets_are_not_filtered_views() {
        let (p, c) = UnixDatagram::pair().unwrap();
        let file = tempfile::tempfile().unwrap();
        packet::send(&p, b"MFD1\x01[]", &[file.as_raw_fd()]).unwrap();
        assert!(receive(c, &run(1), "/notas").is_err());
    }
}
