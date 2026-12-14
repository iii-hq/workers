use super::client::Slot;
use super::{Client, Owner};
use iii_filesystem::GrantMode;
use std::{
    fs::File,
    io::{self, Read, Write},
    os::unix::{fs::FileExt, net::UnixStream},
    time::Duration,
};
const G: [u8; 32] = [0x59; 32];
// Exercise the host and its sequential protocol client, not VMM buffers.
fn read(slot: &Slot, h: u64, off: u64, size: u32) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    let n = slot.read_into(h, off, size.into(), &mut data)?;
    assert_eq!(n, data.len() as u64);
    Ok(data)
}
fn write(slot: &Slot, h: u64, off: u64, mut bytes: &[u8]) -> io::Result<usize> {
    slot.write_from(h, off, bytes.len() as u64, &mut bytes)
        .map(|n| n as usize)
}
fn open(slot: &Slot, flags: u32) -> io::Result<u64> {
    slot.open(flags)
}
fn witness(file: &File) -> Vec<u8> {
    let mut bytes = vec![0; file.metadata().unwrap().len() as usize];
    file.read_exact_at(&mut bytes, 0).unwrap();
    bytes
}

#[test]
fn narrowed_handles_and_positional_io_preserve_each_slot() -> io::Result<()> {
    use GrantMode::{ReadOnly, ReadWrite};
    let a = tempfile::tempfile()?;
    let b = tempfile::tempfile()?;
    a.write_all_at(b"read only", 0)?;
    let (owner, channels) = Owner::new(
        G,
        vec![(a.try_clone()?, ReadOnly), (b.try_clone()?, ReadWrite)],
    )?;
    let client = Client::new(G, channels, vec![ReadOnly, ReadWrite])?;
    assert!(client.slot(2).is_err());
    let ro = client.slot(0)?;
    let rw = client.slot(1)?;
    assert_eq!(ro.size()?, 9);
    let reader = open(&ro, 0)?;
    assert_eq!(read(&ro, reader, 5, 80)?, b"only");
    assert!(read(&ro, reader, 9, 80)?.is_empty());
    for flags in [1, 2, libc::O_TRUNC as u32] {
        assert!(open(&ro, flags).is_err());
    }
    for flags in [3, libc::O_APPEND as u32 | 2, libc::O_CREAT as u32 | 2] {
        assert!(open(&rw, flags).is_err());
    }
    assert!(write(&ro, reader, 0, b"x").is_err());
    let both = open(&rw, 2)?;
    assert!(read(&ro, both, 0, 1).is_err());
    assert!(write(&rw, reader, 0, b"x").is_err());
    assert!(write(&rw, open(&rw, 0)?, 0, b"x").is_err());
    assert!(read(&rw, open(&rw, 1)?, 0, 1).is_err());
    assert!(write(&rw, both, u64::MAX, b"xy").is_err());
    assert!(witness(&b).is_empty());
    let bytes: Vec<_> = (0..2 * 1024 * 1024 + 37usize)
        .map(|i| ((i % 251) ^ (i >> 12)) as u8)
        .collect();
    assert_eq!(write(&rw, both, 3, &bytes)?, bytes.len());
    assert_eq!(read(&rw, both, 3, bytes.len() as u32)?, bytes);
    assert_eq!(witness(&b), [&[0u8; 3][..], &bytes].concat());
    assert_eq!(witness(&a), b"read only");
    rw.release(both)?;
    assert!(read(&rw, both, 0, 1).is_err());
    owner.revoke()?;
    assert!(read(&ro, reader, 0, 1).is_err());
    owner.drain()
}

#[test]
fn overwrites_have_no_lifetime_byte_budget() -> io::Result<()> {
    let file = tempfile::tempfile()?;
    let mode = GrantMode::ReadWrite;
    let (owner, channels) = Owner::new(G, vec![(file.try_clone()?, mode)])?;
    let client = Client::new(G, channels, vec![mode])?;
    let fs = client.slot(0)?;
    let h = open(&fs, 2)?;
    let mut block = vec![0; 256 * 1024];
    for round in 0..257u32 {
        block[..4].copy_from_slice(&round.to_le_bytes());
        assert_eq!(write(&fs, h, 0, &block)?, block.len());
    }
    assert_eq!(witness(&file), block);
    owner.revoke()?;
    owner.drain()
}

fn request(ctrl: &mut UnixStream, generation: [u8; 32], fields: [u64; 7]) -> io::Result<()> {
    ctrl.write_all(&generation)?;
    for field in fields {
        ctrl.write_all(&field.to_le_bytes())?;
    }
    Ok(())
}
fn reply(ctrl: &mut UnixStream) -> io::Result<([u8; 32], u64, u64, u64)> {
    let mut frame = [0; 56];
    ctrl.read_exact(&mut frame)?;
    let word = |i| u64::from_le_bytes(frame[i..i + 8].try_into().unwrap());
    Ok((
        frame[..32].try_into().unwrap(),
        word(32),
        word(40),
        word(48),
    ))
}
fn closed(err: io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::UnexpectedEof
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::NotConnected
            | io::ErrorKind::ConnectionAborted
    )
}

#[test]
fn stale_generation_cannot_open_a_file() -> io::Result<()> {
    let (owner, (mut ctrl, _data)) =
        Owner::new(G, vec![(tempfile::tempfile()?, GrantMode::ReadWrite)])?;
    ctrl.set_read_timeout(Some(Duration::from_secs(5)))?;
    request(&mut ctrl, [0; 32], [1, 2, 0, 0, 0, 0, 2])?;
    match reply(&mut ctrl) {
        Ok((_, seq, status, _)) => {
            assert_eq!(seq, 1);
            assert_ne!(status, 0);
        }
        Err(e) => assert!(closed(e)),
    }
    assert!(*owner.failure_signal().borrow());
    owner.revoke()?;
    owner.drain()?;
    assert!(*owner.failure_signal().borrow());
    owner.drain()
}

#[test]
fn revoke_settles_admitted_write_without_a_success_receipt_or_replay() -> io::Result<()> {
    let file = tempfile::tempfile()?;
    file.write_all_at(b"original", 0)?;
    let (owner, (mut ctrl, mut data)) =
        Owner::new(G, vec![(file.try_clone()?, GrantMode::ReadWrite)])?;
    ctrl.set_read_timeout(Some(Duration::from_secs(5)))?;
    request(&mut ctrl, G, [1, 2, 0, 0, 0, 0, 2])?;
    let (generation, seq, status, h) = reply(&mut ctrl)?;
    assert_eq!((generation, seq, status), (G, 1, 0));
    request(&mut ctrl, G, [2, 4, 0, h, 0, 8, 0])?;
    assert_eq!(reply(&mut ctrl)?, (G, 2, 0, 0));
    data.write_all(b"NEW")?; // No complete payload, no definitive write receipt.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(owner.revoke().and_then(|()| owner.drain()));
    });
    rx.recv_timeout(Duration::from_secs(5))
        .expect("revocation must wake pending I/O")?;
    match reply(&mut ctrl) {
        Ok((g, s, errno, _)) => {
            assert_eq!((g, s), (G, 2));
            assert_ne!(errno, 0);
        }
        Err(e) => assert!(closed(e)),
    }
    // An admitted prefix might have committed. Change the backing object only
    // after drain; queued data or a retried request must not overwrite it.
    file.write_all_at(b"sentinel", 0)?;
    let _ = data.write_all(b"12345");
    match request(&mut ctrl, G, [3, 4, 0, h, 0, 8, 0]).and_then(|()| reply(&mut ctrl)) {
        Ok((g, s, errno, _)) => {
            assert_eq!((g, s), (G, 3));
            assert_ne!(errno, 0);
        }
        Err(e) => assert!(closed(e)),
    }
    assert_eq!(witness(&file), b"sentinel");
    Ok(())
}

#[tokio::test]
async fn peer_eof_is_sticky_but_does_not_prevent_join() -> io::Result<()> {
    let (owner, (ctrl, _data)) = Owner::new(G, vec![])?;
    let mut failure = owner.failure_signal();
    assert!(!*failure.borrow_and_update());
    drop(ctrl);
    tokio::time::timeout(Duration::from_secs(5), failure.changed())
        .await
        .unwrap()
        .unwrap();
    assert!(*failure.borrow_and_update());
    owner.drain()?;
    owner.drain()?;
    assert!(*owner.failure_signal().borrow());
    Ok(())
}

#[test]
fn direct_drain_wakes_partial_control_frame_without_failure() -> io::Result<()> {
    let (owner, (mut ctrl, _data)) = Owner::new(G, vec![])?;
    let failure = owner.failure_signal();
    ctrl.write_all(&G)?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tx.send(owner.drain().and_then(|()| owner.drain())).unwrap();
    });
    rx.recv_timeout(Duration::from_secs(5)).unwrap()?;
    assert!(!*failure.borrow());
    Ok(())
}
