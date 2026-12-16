// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Separate from the file grant lane: one filtered connected endpoint per
//! read-only folder, all in one datagram (`FRV2`). The trusted manager retains
//! authorization and revocation; no backing inode, project directory, issuer
//! control or access-mode choice is carried here. Like `EFM1`, the packet
//! carries a digest that binds the endpoints, in order, to the run and the
//! plan's destinations; the destinations themselves travel in the boot plan.

use super::{invalid, packet};
use crate::folder_host::client::ConfirmedRead;
use crate::folder_host::service::check_view_socket;
use crate::sealed::boot_plan::FolderSlot;
use crate::sealed::caps::MAX_FOLDERS;
use crate::wire::{SealRun, WorkerMount, validate_mounts};
use sha2::{Digest, Sha256};
use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::time::Duration;

const MAGIC: &[u8; 4] = b"FRV2";

pub(crate) struct ReadView {
    guest_path: String,
    endpoint: UnixStream,
}

impl ReadView {
    pub(crate) fn into_parts(self) -> (String, UnixStream) {
        (self.guest_path, self.endpoint)
    }
}

fn check_targets(paths: &[&str]) -> io::Result<()> {
    if !(1..=MAX_FOLDERS).contains(&paths.len()) {
        return Err(invalid("invalid read-view count"));
    }
    // The mount contract owns lexical validation and overlap. No host name is transported.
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

/// Binds the endpoints, in order, to the run and their destinations.
fn digest(run: &SealRun, paths: &[&str]) -> io::Result<[u8; 32]> {
    check_targets(paths)?;
    let mut h = Sha256::new();
    h.update(b"iii/private-folder-view/2\0");
    // Length-prefix variable fields: no delimiter ambiguity, including UTF-8.
    h.update((run.vm_id.len() as u64).to_be_bytes());
    h.update(run.vm_id.as_bytes());
    h.update(run.instance.get().to_be_bytes());
    h.update(run.seal_id.as_str().as_bytes());
    h.update((paths.len() as u64).to_be_bytes());
    for p in paths {
        h.update((p.len() as u64).to_be_bytes());
        h.update(p.as_bytes());
    }
    Ok(h.finalize().into())
}

/// One datagram: every folder's endpoint, in plan order.
pub(crate) fn send(
    socket: &UnixDatagram,
    run: &SealRun,
    folders: &[(&str, &ConfirmedRead)],
) -> io::Result<()> {
    let views = folders
        .iter()
        .map(|(path, lease)| Ok((*path, lease.endpoint_for(run)?)))
        .collect::<io::Result<Vec<_>>>()?;
    send_endpoints(socket, run, &views)
}

/// `send` without the lease check: for tests that stand in for the issuer.
pub(crate) fn send_endpoints(
    socket: &UnixDatagram,
    run: &SealRun,
    views: &[(&str, &UnixStream)],
) -> io::Result<()> {
    let paths: Vec<_> = views.iter().map(|(p, _)| *p).collect();
    let mut data = [0; 36];
    data[..4].copy_from_slice(MAGIC);
    data[4..].copy_from_slice(&digest(run, &paths)?);
    let fds: Vec<RawFd> = views.iter().map(|(_, v)| v.as_raw_fd()).collect();
    packet::send(socket, &data, &fds)
}

/// The plan's `guest_paths`, in order, each with its endpoint.
pub(crate) fn receive(
    socket: &UnixDatagram,
    run: &SealRun,
    guest_paths: &[String],
) -> io::Result<Vec<ReadView>> {
    let paths: Vec<_> = guest_paths.iter().map(String::as_str).collect();
    let expected = digest(run, &paths)?;
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut data = [0; 36];
    let (len, files) = packet::receive(socket, &mut data)?;
    if len != data.len() || &data[..4] != MAGIC || data[4..] != expected {
        return Err(invalid("unexpected read-view identity"));
    }
    if files.len() != paths.len() {
        return Err(invalid("expected one read-view socket per folder"));
    }
    files
        .into_iter()
        .zip(guest_paths)
        .map(|(file, path)| {
            let endpoint = UnixStream::from(OwnedFd::from(file));
            check_view_socket(&endpoint)?;
            Ok(ReadView {
                guest_path: path.clone(),
                endpoint,
            })
        })
        .collect()
}

/// R7 rev 3 (`FRV3`): ONE TreeFs stream for every folder of the run. 36 B
/// (`FRV3` + SHA-256 over the run and the ordered `(guest_path, mode)` of
/// every folder; the folders travel in the plan) and one fd. Replaces `FRV2`
/// (TODO(B, C): switch the callers, then remove `FRV2` and `ReadView`).
#[allow(dead_code)]
const TREE_MAGIC: &[u8; 4] = b"FRV3";

#[allow(dead_code)] // TODO(B, C): the callers.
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
#[allow(dead_code)] // TODO(B, C): the callers.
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
#[allow(dead_code)] // TODO(B, C): the callers.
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
#[allow(dead_code)] // TODO(B, C): the callers.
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

#[cfg(test)]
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
        // An FRV2 packet is not a tree stream.
        let (p, c) = UnixDatagram::pair().unwrap();
        send_endpoints(&p, &run(1), &[("/data/0", &got)]).unwrap();
        assert!(receive_tree(&c, &run(1), &folders[..1]).is_err());
    }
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
    fn carries_only_live_endpoints_for_the_expected_run_and_targets() {
        let (p, c) = UnixDatagram::pair().unwrap();
        let (mut host, view) = UnixStream::pair().unwrap();
        send_endpoints(&p, &run(1), &[("/notas", &view)]).unwrap();
        drop(view);
        let mut views = receive(&c, &run(1), &["/notas".into()]).unwrap();
        let (path, mut reader) = views.remove(0).into_parts();
        assert_eq!(path, "/notas");
        host.write_all(b"note").unwrap();
        let mut bytes = [0; 4];
        reader.read_exact(&mut bytes).unwrap();
        assert_eq!(&bytes, b"note");
        for (r, target) in [(run(2), "/notas"), (run(1), "/other")] {
            let (p, c) = UnixDatagram::pair().unwrap();
            send_endpoints(&p, &run(1), &[("/notas", &reader)]).unwrap();
            assert!(receive(&c, &r, &[target.into()]).is_err());
        }
    }
    #[test]
    fn one_datagram_carries_every_folder_in_order() {
        let pairs: Vec<_> = (0..MAX_FOLDERS)
            .map(|_| UnixStream::pair().unwrap())
            .collect();
        let paths: Vec<String> = (0..MAX_FOLDERS).map(|i| format!("/notas/{i}")).collect();
        let views: Vec<_> = paths
            .iter()
            .zip(&pairs)
            .map(|(p, (_, v))| (p.as_str(), v))
            .collect();
        let (p, c) = UnixDatagram::pair().unwrap();
        send_endpoints(&p, &run(1), &views).unwrap();
        let got = receive(&c, &run(1), &paths).unwrap();
        for (i, ((host, _), view)) in pairs.iter().zip(got).enumerate() {
            let (path, mut reader) = view.into_parts();
            assert_eq!(path, paths[i]);
            (&*host).write_all(&[i as u8]).unwrap();
            let mut b = [0];
            reader.read_exact(&mut b).unwrap();
            assert_eq!(b[0], i as u8);
        }
        // Another order, a missing folder or one too many is not this plan.
        let (p, c) = UnixDatagram::pair().unwrap();
        send_endpoints(&p, &run(1), &views).unwrap();
        let mut reversed = paths.clone();
        reversed.reverse();
        assert!(receive(&c, &run(1), &reversed).is_err());
        let (p, c) = UnixDatagram::pair().unwrap();
        send_endpoints(&p, &run(1), &views).unwrap();
        assert!(receive(&c, &run(1), &paths[1..]).is_err());
        let extra = UnixStream::pair().unwrap();
        let mut more = views.clone();
        more.push(("/notas/extra", &extra.0));
        let (p, _) = UnixDatagram::pair().unwrap();
        assert!(send_endpoints(&p, &run(1), &more).is_err());
    }
    #[test]
    fn thirty_three_folders_are_refused_before_the_packet_is_read() {
        let paths: Vec<String> = (0..=MAX_FOLDERS).map(|i| format!("/notas/{i}")).collect();
        let pairs: Vec<_> = (0..=MAX_FOLDERS)
            .map(|_| UnixStream::pair().unwrap())
            .collect();
        let views: Vec<_> = paths
            .iter()
            .zip(&pairs)
            .map(|(p, (_, v))| (p.as_str(), v))
            .collect();
        let (p, c) = UnixDatagram::pair().unwrap();
        assert!(send_endpoints(&p, &run(1), &views).is_err());
        // A planned 33 is refused without consuming a queued packet.
        send_endpoints(&p, &run(1), &views[..1]).unwrap();
        assert!(receive(&c, &run(1), &paths).is_err());
        assert_eq!(receive(&c, &run(1), &paths[..1]).unwrap().len(), 1);
        assert!(receive(&c, &run(1), &[]).is_err());
    }
    #[test]
    fn mismatched_paths_are_not_this_plan() {
        let pairs: Vec<_> = (0..2).map(|_| UnixStream::pair().unwrap()).collect();
        let sent = ["/notas/0", "/notas/1"];
        let views: Vec<_> = sent.iter().zip(&pairs).map(|(p, (_, v))| (*p, v)).collect();
        // Same count, one other name; and a byte that differs.
        for expected in [["/notas/0", "/notas/x"], ["/notas/0", "/notas/10"]] {
            let (p, c) = UnixDatagram::pair().unwrap();
            send_endpoints(&p, &run(1), &views).unwrap();
            let expected: Vec<String> = expected.iter().map(|s| (*s).into()).collect();
            assert!(receive(&c, &run(1), &expected).is_err());
        }
        // Overlapping, repeated or reserved destinations: neither end takes them.
        for bad in [
            ["/notas", "/notas/0"],
            ["/notas/0", "/notas/0"],
            ["/mnt/a", "/notas/1"],
            ["/notas/0", "relative"],
        ] {
            let (p, c) = UnixDatagram::pair().unwrap();
            let views: Vec<_> = bad.iter().zip(&pairs).map(|(p, (_, v))| (*p, v)).collect();
            assert!(send_endpoints(&p, &run(1), &views).is_err(), "{bad:?}");
            let bad: Vec<String> = bad.iter().map(|s| (*s).into()).collect();
            assert!(receive(&c, &run(1), &bad).is_err());
        }
    }
    #[test]
    fn the_right_digest_with_other_rights_is_refused() {
        let paths: Vec<String> = vec!["/notas/0".into(), "/notas/1".into()];
        let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
        let mut data = b"FRV2".to_vec();
        data.extend_from_slice(&digest(&run(1), &refs).unwrap());
        let (a, _) = UnixStream::pair().unwrap();
        let (b, _) = UnixStream::pair().unwrap();
        let file = tempfile::tempfile().unwrap();
        for rights in [
            vec![a.as_raw_fd()],
            vec![a.as_raw_fd(), b.as_raw_fd(), a.as_raw_fd()],
            vec![a.as_raw_fd(), file.as_raw_fd()],
            vec![],
        ] {
            let (p, c) = UnixDatagram::pair().unwrap();
            packet::send(&p, &data, &rights).unwrap();
            assert!(receive(&c, &run(1), &paths).is_err(), "{rights:?}");
        }
        let (p, c) = UnixDatagram::pair().unwrap();
        packet::send(&p, &data, &[a.as_raw_fd(), b.as_raw_fd()]).unwrap();
        assert_eq!(receive(&c, &run(1), &paths).unwrap().len(), 2);
    }
    #[test]
    fn file_grant_packets_are_not_filtered_views() {
        let (p, c) = UnixDatagram::pair().unwrap();
        let file = tempfile::tempfile().unwrap();
        packet::send(&p, b"MFD1\x01[]", &[file.as_raw_fd()]).unwrap();
        assert!(receive(&c, &run(1), &["/notas".into()]).is_err());
    }
}
