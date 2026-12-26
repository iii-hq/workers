// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Separate from the file grant lane: the run's ONE TreeFs stream for every
//! folder (`FRV3`). The trusted manager and the folder proxy retain
//! authorization and revocation; no backing inode, project directory or host
//! name is carried here. Like `EFM1`, the packet carries a digest that binds
//! the stream to the run and the plan's ordered `(guest_path, mode)`; the
//! folders themselves travel in the boot plan.

use super::{check_view_socket, invalid, packet};
use crate::sealed::boot_plan::FolderSlot;
use crate::wire::{SealRun, WorkerMount, validate_mounts};
use sha2::{Digest, Sha256};
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::time::Duration;

/// 36 B (`FRV3` + SHA-256 over the run and the ordered `(guest_path, mode)`
/// of every folder) and one fd.
const TREE_MAGIC: &[u8; 4] = b"FRV3";

fn tree_digest(run: &SealRun, folders: &[FolderSlot]) -> io::Result<[u8; 32]> {
    let paths: Vec<&str> = folders.iter().map(|f| f.guest_path.as_str()).collect();
    check_tree_targets(&paths)?;
    let mut h = Sha256::new();
    h.update(b"iii/private-folder-view/3\0");
    h.update((run.vm_id.len() as u64).to_be_bytes());
    h.update(run.vm_id.as_bytes());
    h.update(run.instance.get().to_be_bytes());
    h.update(run.seal_id.as_str().as_bytes());
    h.update((folders.len() as u64).to_be_bytes());
    for f in folders {
        h.update((f.guest_path.len() as u64).to_be_bytes());
        h.update(f.guest_path.as_bytes());
        h.update([u8::from(f.read_only)]);
    }
    Ok(h.finalize().into())
}

/// No count cap: the plan, not this packet, carries the folders.
fn check_tree_targets(paths: &[&str]) -> io::Result<()> {
    if paths.is_empty() {
        return Err(invalid("invalid read-view count"));
    }
    validate_mounts(
        &paths
            .iter()
            .map(|p| WorkerMount {
                host_path: "/".into(),
                guest_path: (*p).into(),
                read_only: true,
            })
            .collect::<Vec<_>>(),
    )
    .map_err(|_| invalid("invalid read-view destination"))?;
    if paths
        .iter()
        .any(|p| p.as_bytes().contains(&0) || *p == "/mnt" || p.starts_with("/mnt/"))
    {
        return Err(invalid("reserved read-view destination"));
    }
    Ok(())
}

/// One datagram: the run's TreeFs stream, bound to the plan's folders.
pub(crate) fn send_tree(
    socket: &UnixDatagram,
    run: &SealRun,
    folders: &[FolderSlot],
    stream: &UnixStream,
) -> io::Result<()> {
    let mut data = [0; 36];
    data[..4].copy_from_slice(TREE_MAGIC);
    data[4..].copy_from_slice(&tree_digest(run, folders)?);
    packet::send(socket, &data, &[stream.as_raw_fd()])
}

/// The TreeFs stream for exactly the plan's `folders`, in order.
pub(crate) fn receive_tree(
    socket: &UnixDatagram,
    run: &SealRun,
    folders: &[FolderSlot],
) -> io::Result<UnixStream> {
    let expected = tree_digest(run, folders)?;
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut data = [0; 36];
    let (len, mut files) = packet::receive(socket, &mut data)?;
    if len != data.len() || &data[..4] != TREE_MAGIC || data[4..] != expected {
        return Err(invalid("unexpected folder stream identity"));
    }
    let (Some(file), true) = (files.pop(), files.is_empty()) else {
        return Err(invalid("expected one folder stream"));
    };
    let stream = UnixStream::from(OwnedFd::from(file));
    check_view_socket(&stream)?;
    Ok(stream)
}

// macOS: receive is `platform::recv_fds` (agent B1); these run there once it lands.
#[cfg(all(test, target_os = "linux"))]
mod tree_tests {
    use super::*;
    use std::io::{Read, Write};
    fn run(n: u64) -> SealRun {
        SealRun {
            vm_id: "test".into(),
            instance: n.try_into().unwrap(),
            seal_id: "a".repeat(32).try_into().unwrap(),
        }
    }
    fn slots(n: usize) -> Vec<FolderSlot> {
        (0..n)
            .map(|i| FolderSlot {
                guest_path: format!("/data/{i}"),
                read_only: i % 2 == 0,
            })
            .collect()
    }
    #[test]
    fn one_stream_serves_many_folders_bound_to_run_paths_and_modes() {
        let folders = slots(300);
        let (p, c) = UnixDatagram::pair().unwrap();
        let (mut proxy, view) = UnixStream::pair().unwrap();
        send_tree(&p, &run(1), &folders, &view).unwrap();
        drop(view);
        let mut got = receive_tree(&c, &run(1), &folders).unwrap();
        proxy.write_all(b"tree").unwrap();
        let mut b = [0; 4];
        got.read_exact(&mut b).unwrap();
        assert_eq!(&b, b"tree");
        let mut flipped = folders.clone();
        flipped[7].read_only = !flipped[7].read_only;
        let mut reversed = folders.clone();
        reversed.reverse();
        for (r, f) in [
            (run(2), &folders),
            (run(1), &flipped),
            (run(1), &reversed),
            (run(1), &folders[1..].to_vec()),
        ] {
            let (p, c) = UnixDatagram::pair().unwrap();
            send_tree(&p, &run(1), &folders, &got).unwrap();
            assert!(receive_tree(&c, &r, f).is_err());
        }
    }
}
