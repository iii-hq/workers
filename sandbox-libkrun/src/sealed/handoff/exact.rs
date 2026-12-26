// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Bootstrap metadata only. All file contents use the separate SDK byte lane.
//! A digest correlates the ordered slots to a run; authority is the live host
//! owner and the two private endpoints, never knowledge of this digest.
use super::{check_view_socket, invalid, packet};
use crate::{
    sealed::boot_plan::ExactSlot,
    wire::{SealRun, WorkerMount, validate_mounts},
};
use sha2::{Digest, Sha256};
use std::{
    io,
    os::{
        fd::AsRawFd,
        unix::net::{UnixDatagram, UnixStream},
    },
};
use std::{os::fd::OwnedFd, time::Duration};

pub(crate) type Channels = (UnixStream, UnixStream);
pub(crate) struct View {
    pub(crate) slots: Vec<ExactSlot>,
    pub(crate) generation: [u8; 32],
    pub(crate) channels: Channels,
}

pub(crate) fn generation(run: &SealRun, slots: &[ExactSlot]) -> io::Result<[u8; 32]> {
    // No count cap: the digest covers every slot.
    if slots.is_empty()
        || slots.iter().any(|s| {
            s.guest_path.contains('\0')
                || s.guest_path == "/mnt"
                || s.guest_path.starts_with("/mnt/")
        })
    {
        return Err(invalid("invalid mediated slots"));
    }
    validate_mounts(
        &slots
            .iter()
            .map(|s| WorkerMount {
                host_path: "/".into(),
                guest_path: s.guest_path.clone(),
                read_only: s.read_only,
            })
            .collect::<Vec<_>>(),
    )
    .map_err(|_| invalid("invalid mediated targets"))?;
    let mut h = Sha256::new();
    h.update(b"iii/private-exact-file/1\0");
    // Length-prefix variable fields: no delimiter ambiguity, including UTF-8.
    h.update((run.vm_id.len() as u64).to_be_bytes());
    h.update(run.vm_id.as_bytes());
    h.update(run.instance.get().to_be_bytes());
    h.update(run.seal_id.as_str().as_bytes());
    h.update((slots.len() as u64).to_be_bytes());
    for s in slots {
        h.update((s.guest_path.len() as u64).to_be_bytes());
        h.update(s.guest_path.as_bytes());
        h.update([u8::from(s.read_only)]);
    }
    Ok(h.finalize().into())
}

fn check(channels: &Channels) -> io::Result<()> {
    check_view_socket(&channels.0)?;
    check_view_socket(&channels.1)?;
    let a = nix::sys::stat::fstat(&channels.0)?;
    let b = nix::sys::stat::fstat(&channels.1)?;
    if (a.st_dev, a.st_ino) == (b.st_dev, b.st_ino) {
        return Err(invalid("duplicate mediated endpoint"));
    }
    Ok(())
}

pub(crate) fn send(
    socket: &UnixDatagram,
    run: &SealRun,
    slots: &[ExactSlot],
    channels: &Channels,
) -> io::Result<()> {
    check(channels)?;
    let mut metadata = [0; 36];
    metadata[..4].copy_from_slice(b"EFM1");
    metadata[4..].copy_from_slice(&generation(run, slots)?);
    packet::send(
        socket,
        &metadata,
        &[channels.0.as_raw_fd(), channels.1.as_raw_fd()],
    )
}

pub(crate) fn receive(
    socket: &UnixDatagram,
    run: &SealRun,
    slots: Vec<ExactSlot>,
) -> io::Result<View> {
    let generation = generation(run, &slots)?;
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut metadata = [0; 36];
    let (n, rights) = packet::receive(socket, &mut metadata)?;
    if n != metadata.len() || &metadata[..4] != b"EFM1" || metadata[4..] != generation {
        return Err(invalid("inconsistent mediated grant handoff"));
    }
    let [ctrl, data] =
        <[_; 2]>::try_from(rights).map_err(|_| invalid("expected both mediated endpoints"))?;
    let channels = (
        UnixStream::from(OwnedFd::from(ctrl)),
        UnixStream::from(OwnedFd::from(data)),
    );
    check(&channels)?;
    Ok(View {
        slots,
        generation,
        channels,
    })
}

// macOS: receive is `platform::recv_fds` (agent B1); these run there once it lands.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    fn run(i: u64) -> SealRun {
        SealRun {
            vm_id: "r".into(),
            instance: i.try_into().unwrap(),
            seal_id: "a".repeat(32).try_into().unwrap(),
        }
    }
    fn slots(ro: bool) -> Vec<ExactSlot> {
        vec![ExactSlot {
            guest_path: "/data/a".into(),
            read_only: ro,
        }]
    }
    #[test]
    fn receivers_get_distinct_lanes_for_the_expected_generation_and_slots() -> io::Result<()> {
        let (mut host, ctrl) = UnixStream::pair()?;
        let (mut source, data) = UnixStream::pair()?;
        let channels = (ctrl, data);
        for (instance, ro) in [(1, true), (2, true), (1, false)] {
            let (p, c) = UnixDatagram::pair()?;
            send(&p, &run(1), &slots(true), &channels)?;
            let view = receive(&c, &run(instance), slots(ro));
            if instance != 1 || !ro {
                assert!(view.is_err());
                continue;
            }
            let mut view = view?;
            assert_eq!(view.generation, generation(&run(1), &slots(true))?);
            assert!(view.slots[0].read_only);
            host.write_all(b"C")?;
            source.write_all(b"D")?;
            let mut b = [0];
            view.channels.0.read_exact(&mut b)?;
            assert_eq!(b, *b"C");
            view.channels.1.read_exact(&mut b)?;
            assert_eq!(b, *b"D");
        }
        let (p, _) = UnixDatagram::pair()?;
        assert!(
            send(
                &p,
                &run(1),
                &slots(true),
                &(channels.0.try_clone()?, channels.0)
            )
            .is_err()
        );
        Ok(())
    }
    #[test]
    fn one_handoff_carries_50k_exact_files() -> io::Result<()> {
        let many = |n: usize| -> Vec<ExactSlot> {
            (0..n)
                .map(|i| ExactSlot {
                    guest_path: format!("/data/f{i}"),
                    read_only: i % 64 != 0,
                })
                .collect()
        };
        let (host, ctrl) = UnixStream::pair()?;
        let (source, data) = UnixStream::pair()?;
        let (p, c) = UnixDatagram::pair()?;
        send(&p, &run(1), &many(50_000), &(ctrl, data))?;
        let view = receive(&c, &run(1), many(50_000))?;
        assert_eq!(view.slots.len(), 50_000);
        drop((host, source));
        assert!(generation(&run(1), &many(0)).is_err());
        // Each slot counts: one mode more or less is another generation.
        let mut other = many(50_000);
        other[49_999].read_only = !other[49_999].read_only;
        assert_ne!(generation(&run(1), &other)?, view.generation);
        Ok(())
    }
    #[test]
    fn ordinary_files_are_never_accepted_as_data_channels() -> io::Result<()> {
        let file = tempfile::tempfile()?;
        let (p, c) = UnixDatagram::pair()?;
        let mut metadata = b"EFM1".to_vec();
        metadata.extend_from_slice(&generation(&run(1), &slots(false))?);
        packet::send(&p, &metadata, &[file.as_raw_fd(), file.as_raw_fd()])?;
        assert!(receive(&c, &run(1), slots(false)).is_err());
        Ok(())
    }
}
