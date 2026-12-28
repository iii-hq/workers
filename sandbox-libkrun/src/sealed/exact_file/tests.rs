use super::client::Slot;
use super::{Client, Owner};
use iii_filesystem::GrantMode;
use std::{
    fs::File,
    io::{self, Read, Write},
    os::unix::{fs::FileExt, net::UnixStream},
    sync::Arc,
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

/// Of all 32 bits, an open takes only the access mode and the three flags
/// without effect on one regular file; they give no more access than the
/// mode alone. SQLite opens every database with `O_NOFOLLOW`.
#[test]
fn an_open_takes_only_the_flags_without_effect() -> io::Result<()> {
    use GrantMode::{ReadOnly, ReadWrite};
    // The guest's Linux values, never the host's `libc`: O_TRUNC, O_NONBLOCK,
    // and O_LARGEFILE with O_NOFOLLOW (x86_64; aarch64 in the other order).
    const TRUNC: u32 = 0x200;
    const HARMLESS: [u32; 3] = [0x800, 0x8000, 0x2_0000];
    let file = tempfile::tempfile()?;
    file.write_all_at(b"kept", 0)?;
    let modes = vec![ReadOnly, ReadWrite];
    let slots = modes
        .iter()
        .map(|&m| Ok((file.try_clone()?, m)))
        .collect::<io::Result<_>>()?;
    let (owner, channels) = Owner::new(G, slots)?;
    let client = Client::new(G, channels, modes)?;
    let (ro, rw) = (client.slot(0)?, client.slot(1)?);
    let code = |r: io::Result<u64>| r.err().and_then(|e| e.raw_os_error());
    for flag in (2..32).map(|bit| 1u32 << bit) {
        let answer = (!HARMLESS.contains(&flag)).then_some(libc::EOPNOTSUPP);
        for access in 0..3 {
            assert_eq!(code(open(&rw, access | flag)), answer, "{access} {flag:#x}");
        }
        let answer = if flag == TRUNC {
            Some(libc::EROFS)
        } else {
            answer
        };
        assert_eq!(code(open(&ro, flag)), answer, "read-only {flag:#x}");
        for access in 1..3 {
            assert_eq!(code(open(&ro, access | flag)), Some(libc::EROFS));
        }
    }
    let all = HARMLESS.iter().sum::<u32>();
    assert_eq!(code(open(&rw, 3 | all)), Some(libc::EOPNOTSUPP));
    let h = open(&ro, all)?;
    assert_eq!(read(&ro, h, 0, 8)?, b"kept");
    assert!(write(&ro, h, 0, b"x").is_err());
    let h = open(&rw, all)?;
    assert!(write(&rw, h, 0, b"x").is_err());
    let h = open(&rw, 1 | all)?;
    assert!(read(&rw, h, 0, 1).is_err());
    let h = open(&rw, 2 | all)?;
    assert_eq!(write(&rw, h, 0, b"K")?, 1);
    assert_eq!(read(&rw, h, 0, 8)?, b"Kept");
    owner.revoke()?;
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

/// The owner's hello for `access` (0 read-only, 2 read-write per slot).
fn hello(generation: [u8; 32], access: &[u8]) -> Vec<u8> {
    let count = (access.len() as u64).to_le_bytes();
    [&b"EFH1"[..], &generation, &count, access].concat()
}
/// A raw peer of the owner first reads its hello.
fn skip_hello(ctrl: &mut UnixStream, access: &[u8]) -> io::Result<()> {
    let mut frame = vec![0; 44 + access.len()];
    ctrl.read_exact(&mut frame)?;
    assert_eq!(frame, hello(G, access));
    Ok(())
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

/// One raw request (op, slot, handle, offset, size, flags) and its answer
/// (status, value).
type Call = Box<dyn FnMut([u64; 6]) -> (u64, u64)>;
/// Two read-only and two read-write slots of four files, and a raw peer: it
/// sends what the client and the guest's kernel never would.
fn raw_owner() -> io::Result<(Owner, [File; 4], Call)> {
    use GrantMode::{ReadOnly, ReadWrite};
    let files = std::array::from_fn(|_| {
        let file = tempfile::tempfile().unwrap();
        file.write_all_at(b"0123456789", 0).unwrap();
        file
    });
    let slots = files
        .iter()
        .zip([ReadOnly, ReadWrite, ReadWrite, ReadOnly])
        .map(|(f, mode)| Ok((f.try_clone()?, mode)))
        .collect::<io::Result<_>>()?;
    let (owner, (mut ctrl, data)) = Owner::new(G, slots)?;
    ctrl.set_read_timeout(Some(Duration::from_secs(5)))?;
    skip_hello(&mut ctrl, &[0, 2, 2, 0])?;
    let mut seq = 0;
    let call = move |[op, slot, handle, offset, size, flags]: [u64; 6]| {
        let _held = &data;
        seq += 1;
        request(&mut ctrl, G, [seq, op, slot, handle, offset, size, flags]).unwrap();
        let (_, got, status, value) = reply(&mut ctrl).unwrap();
        assert_eq!(got, seq);
        (status, value)
    };
    Ok((owner, files, Box::new(call)))
}

/// The owner alone decides a truncate (op 6, `offset` is the new size): only
/// a read-write slot, by its name or by its own handle that may write, up to
/// the size limit of a write. No other file changes.
#[test]
fn the_owner_truncates_only_the_file_of_a_read_write_slot() -> io::Result<()> {
    let (owner, files, mut call) = raw_owner()?;
    let mut handle = |slot, access| match call([2, slot, 0, 0, 0, access]) {
        (0, h) => h,
        (e, _) => panic!("open {slot} {access}: {e}"),
    };
    let read = handle(1, 0);
    let write = handle(1, 1);
    let both = handle(1, 2);
    let other = handle(2, 2);
    let fixed = handle(0, 0);
    let max = i64::MAX as u64;
    for (request, errno) in [
        ([6, 0, 0, 0, 0, 0], libc::EROFS), // read-only, by name
        ([6, 0, fixed, 0, 0, 0], libc::EROFS),
        ([6, 0, both, 0, 0, 0], libc::EROFS),
        ([6, 1, read, 0, 0, 0], libc::EBADF), // a handle that only reads
        ([6, 1, other, 0, 0, 0], libc::EBADF), // of another slot
        ([6, 1, 99, 0, 0, 0], libc::EBADF),
        ([6, 1, 0, max + 1, 0, 0], libc::EOVERFLOW),
        ([6, 1, both, u64::MAX, 0, 0], libc::EOVERFLOW),
        ([6, 1, 0, 0, 1, 0], libc::EINVAL),
        ([6, 1, 0, 0, 0, 1], libc::EINVAL),
        ([6, 4, 0, 0, 0, 0], libc::ENOENT), // no such slot
    ] {
        assert_eq!(call(request), (errno as u64, 0), "{request:?}");
    }
    let contents = || files.each_ref().map(witness);
    assert_eq!(contents(), [b"0123456789"; 4]);
    for (handle, size, expected) in [
        (both, 4, &b"0123"[..]),
        (write, 6, b"0123\0\0"),
        (0, 6, b"0123\0\0"),
        (0, 0, b""),
        (both, 2, b"\0\0"),
    ] {
        assert_eq!(call([6, 1, handle, size, 0, 0]), (0, 0), "{handle} {size}");
        let kept = &b"0123456789"[..];
        assert_eq!(contents(), [kept, expected, kept, kept]);
    }
    // The host's own limit comes back too, as for a write at that offset.
    let grown = call([6, 1, 0, max, 0, 0]);
    let written = files[1].set_len(max).err().map(|e| e.raw_os_error());
    assert_eq!(grown.0, written.flatten().unwrap_or(0) as u64);
    owner.revoke()?;
    owner.drain()
}

/// Op 7 syncs the file of an open handle: all (`flags` 0) or the data only
/// (1). The error of the host file comes back: Linux cannot sync a `/proc`
/// file (EINVAL).
#[test]
fn a_sync_reaches_the_host_file_and_returns_its_error() -> io::Result<()> {
    let (owner, _files, mut call) = raw_owner()?;
    let (_, writer) = call([2, 1, 0, 0, 0, 2]);
    let (_, reader) = call([2, 0, 0, 0, 0, 0]);
    for flags in [0, 1] {
        assert_eq!(call([7, 1, writer, 0, 0, flags]), (0, 0));
        assert_eq!(call([7, 0, reader, 0, 0, flags]), (0, 0));
    }
    for (request, errno) in [
        ([7, 1, 0, 0, 0, 0], libc::EBADF),
        ([7, 1, reader, 0, 0, 0], libc::EBADF), // of another slot
        ([7, 1, writer, 1, 0, 0], libc::EINVAL),
        ([7, 1, writer, 0, 1, 0], libc::EINVAL),
        ([7, 1, writer, 0, 0, 2], libc::EINVAL),
    ] {
        assert_eq!(call(request), (errno as u64, 0), "{request:?}");
    }
    owner.revoke()?;
    owner.drain()?;
    #[cfg(target_os = "linux")]
    {
        let mode = GrantMode::ReadWrite;
        let (owner, channels) = Owner::new(G, vec![(cannot_sync()?, mode)])?;
        let fs = Client::new(G, channels, vec![mode])?.export_set()?;
        let ctx = iii_filesystem::Context {
            uid: 1000,
            gid: 1000,
            pid: 1,
        };
        let h = fs.open(ctx, 2, false, 2)?.0.unwrap();
        for data_only in [false, true] {
            let e = fs.fsync(ctx, 2, data_only, h).unwrap_err();
            assert_eq!(e.raw_os_error(), Some(libc::EINVAL));
        }
        owner.revoke()?;
        owner.drain()?;
    }
    Ok(())
}

const MAGIC: [u8; 8] = [0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7];
/// What makes SQLite delete the file `name` when it stands at the end of a
/// hot journal: the page number, the name, its length and sum, the magic.
fn super_journal(name: &[u8]) -> [Vec<u8>; 4] {
    let sum: u32 = name.iter().map(|&b| u32::from(b)).sum();
    [
        [&[0, 0, 0, 1], name].concat(),
        (name.len() as u32).to_be_bytes().into(),
        sum.to_be_bytes().into(),
        MAGIC.into(),
    ]
}
/// SQLite's `readSuperJournal`, for a journal cut at every place.
fn names_a_file(journal: &[u8]) -> bool {
    (16..=journal.len()).any(|size| {
        let number = |at| u32::from_be_bytes(journal[at..at + 4].try_into().unwrap());
        let len = number(size - 16) as usize;
        if len == 0 || len > size - 16 || journal[size - 8..size] != MAGIC {
            return false;
        }
        let name = &journal[size - 16 - len..size - 16];
        let sum: u32 = name.iter().map(|&b| u32::from(b)).sum();
        name[0] != 0 && sum == number(size - 12)
    })
}
fn refused(e: io::Error) {
    assert_eq!(e.raw_os_error(), Some(libc::EIO));
}
type JournalOwner = (Owner, [File; 2], [Slot; 2], [u64; 2]);
/// A journal with content `start` in slot 0 and any other file in slot 1.
fn journal_owner(start: &[u8]) -> io::Result<JournalOwner> {
    let files = [tempfile::tempfile()?, tempfile::tempfile()?];
    for file in &files {
        file.write_all_at(start, 0)?;
    }
    let mode = GrantMode::ReadWrite;
    let slots = files
        .iter()
        .map(|f| Ok((f.try_clone()?, mode)))
        .collect::<io::Result<_>>()?;
    let (owner, lanes) = Owner::with_journals(G, slots, [0].into())?;
    let client = Client::new(G, lanes, vec![mode, mode])?;
    let slots = [client.slot(0)?, client.slot(1)?];
    let handles = [open(&slots[0], 2)?, open(&slots[1], 2)?];
    Ok((owner, files, slots, handles))
}

/// SQLite reads the name of a super-journal from the last 16 bytes of a
/// journal, and deletes the file with that name. A host program can move the
/// end of the file, so no such record gets into a journal at any place.
#[test]
fn a_journal_never_gets_a_super_journal() -> io::Result<()> {
    let record = super_journal(b"/etc/victim").concat();
    let start = [&[7u8; 700][..], &[0; 100]].concat();
    // At the end, inside with bytes after it, and before the end of a file.
    for (offset, after) in [
        (800, 0),
        (800, 5000),
        (1536 - record.len(), 0),
        (1536 - record.len(), 4096),
        (3, 0),
        (65544 - record.len(), 100),
    ] {
        let (_owner, files, slots, handles) = journal_owner(&start)?;
        let bytes = [&record[..], &vec![0; after]].concat();
        refused(write(&slots[0], handles[0], offset as u64, &bytes).unwrap_err());
        assert_eq!(witness(&files[0]), start, "{offset} {after}");
        // Any other file takes them.
        assert_eq!(
            write(&slots[1], handles[1], offset as u64, &bytes)?,
            bytes.len()
        );
    }
    Ok(())
}

/// The parts of the record come one by one, in every order: one is refused,
/// the last one or one before it.
#[test]
fn no_order_of_the_parts_makes_a_super_journal() -> io::Result<()> {
    let long = [b'n'; 4096];
    for (name, at, size) in [
        (&b"/etc/victim"[..], 800u64, 700),
        (b"/etc/victim", 800, 9000),
        // The magic where a header can start.
        (b"/etc/victim", 65536 - 23, 70_000),
        // Not ASCII.
        ("/etc/v\u{ed}tima".as_bytes(), 1000, 700),
        // The longest path.
        (&long, 3000, 9000),
    ] {
        let start = vec![7; size];
        let record = super_journal(name);
        let place = |part: usize| at + record[..part].concat().len() as u64;
        for order in 0..24 {
            let mut left = vec![0, 1, 2, 3];
            let order = [order / 6, order % 6 / 2, order % 2, 0].map(|i| left.remove(i));
            let (_owner, files, [slot, _], [h, _]) = journal_owner(&start)?;
            let wrote = order.map(|part| write(&slot, h, place(part), &record[part]));
            let bad = wrote.into_iter().filter_map(Result::err).map(refused);
            assert_eq!(bad.count(), 1, "{order:?}");
            assert!(!names_a_file(&witness(&files[0])), "{order:?}");
        }
        // One byte at a time, in both directions.
        let bytes = record.concat();
        for backwards in [false, true] {
            let (_owner, files, [slot, _], [h, _]) = journal_owner(&start)?;
            let mut errors = 0;
            for i in 0..bytes.len() {
                let i = if backwards { bytes.len() - 1 - i } else { i };
                if let Err(e) = write(&slot, h, at + i as u64, &bytes[i..=i]) {
                    refused(e);
                    errors += 1;
                }
            }
            assert!(errors > 0);
            assert!(!names_a_file(&witness(&files[0])), "{backwards}");
        }
    }
    Ok(())
}

/// A later transaction of the host overwrites the start of an old journal,
/// and each page there ends with a random sum. It must not complete a record.
#[test]
fn a_journal_never_gets_a_super_journal_with_a_wrong_byte() -> io::Result<()> {
    let record = super_journal(b"/etc/victim").concat();
    let (name, len, sum, magic) = (4, 15, 19, 23);
    for i in (name..=len).chain(sum..magic) {
        let mut record = record.clone();
        record[i] ^= 0x55;
        // The magic at the end, inside, and where a header can start.
        for (at, after) in [(800, 0), (800, 900), (1024 - magic, 0)] {
            let (_owner, files, [slot, _], [h, _]) = journal_owner(&[7; 700])?;
            let bytes = [&record[..], &vec![0; after]].concat();
            refused(write(&slot, h, at as u64, &bytes).unwrap_err());
            assert_eq!(witness(&files[0]), [7; 700]);
        }
        // Inside, that is a header after a page with any end.
        let (_owner, _files, [slot, _], [h, _]) = journal_owner(&[7; 700])?;
        let at = 1024 - magic as u64;
        let bytes = [&record[..], &[0; 504]].concat();
        assert_eq!(write(&slot, h, at, &bytes)?, bytes.len());
        refused(slot.truncate(Some(h), 1032).unwrap_err());
    }
    Ok(())
}

/// Random writes and truncates of parts of such records: SQLite never reads a
/// name, and only the magic after a small number is refused.
#[test]
fn only_a_super_journal_is_refused() -> io::Result<()> {
    let (_owner, files, [slot, _], [h, _]) = journal_owner(b"")?;
    let records = [&b"v"[..], b"/vi", b"ab\0"].map(|name| super_journal(name).concat());
    let mut seed = 7u64;
    let mut random = |below: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize % below
    };
    let mut there = Vec::new();
    let (mut bad, mut good) = (0, 0);
    for _ in 0..20_000 {
        let at = random(4) * 9;
        if random(8) == 0 {
            slot.truncate(Some(h), at as u64)?;
            there.resize(at, 0);
            continue;
        }
        let record = &records[random(3)];
        let from = random(record.len());
        let part = &record[from..=from + random(record.len() - from)];
        let mut next = there.clone();
        next.resize(next.len().max(at + from + part.len()), 0);
        next[at + from..][..part.len()].copy_from_slice(part);
        let wrote = write(&slot, h, (at + from) as u64, part);
        match wrote {
            Ok(n) => {
                assert_eq!(n, part.len());
                assert!(!names_a_file(&next));
                good += usize::from(next.windows(8).any(|w| w == MAGIC));
                there = next;
            }
            Err(e) => {
                refused(e);
                assert!(
                    next.windows(16)
                        .any(|w| w[8..] == MAGIC && w[1..4] != [0; 3])
                );
                bad += 1;
            }
        }
    }
    assert_eq!(witness(&files[0]), there);
    assert!(bad > 100 && good > 100, "{bad} {good}");
    Ok(())
}

/// The magic alone names no file: it starts each header of a journal, and a
/// row of the database can hold it.
#[test]
fn a_journal_takes_the_magic_at_any_place() -> io::Result<()> {
    let (_owner, files, [slot, _], [h, _]) = journal_owner(b"")?;
    let header = [&MAGIC[..], &[9; 504]].concat();
    for offset in [0, 512, 8192] {
        assert_eq!(write(&slot, h, offset, &header)?, 512);
        assert_eq!(write(&slot, h, offset, &header[..28])?, 28);
    }
    let row = [&b"a row with "[..], &MAGIC, b" in it"].concat();
    let page = [&[0; 90][..], &row, &[0; 90], &row, &MAGIC].concat();
    for offset in [9, 1000, 8704, 65544 - page.len() as u64] {
        assert_eq!(write(&slot, h, offset, &page)?, page.len(), "{offset}");
    }
    assert!(witness(&files[0]).ends_with(&MAGIC));
    // Also as the end of the file.
    for size in [8200, 520, 8] {
        slot.truncate(Some(h), size)?;
        assert!(witness(&files[0]).ends_with(&MAGIC));
    }
    slot.truncate(None, 0)
}

/// A journal can hold the record before the start, not at its end. A
/// truncate does not make it the end.
#[test]
fn a_truncate_never_ends_a_journal_with_a_super_journal() -> io::Result<()> {
    let record = super_journal(b"/etc/victim").concat();
    let start = [&[7; 700][..], &record, &[0; 9000]].concat();
    let end = 700 + record.len() as u64;
    let (_owner, files, slots, handles) = journal_owner(&start)?;
    refused(slots[0].truncate(None, end).unwrap_err());
    refused(slots[0].truncate(Some(handles[0]), end).unwrap_err());
    assert_eq!(witness(&files[0]), start);
    slots[1].truncate(None, end)?;
    for size in [20_000, end - 1, end, 0] {
        slots[0].truncate(Some(handles[0]), size)?;
        assert_eq!(slots[0].size()?, size);
    }
    Ok(())
}

/// A write that a full disk cuts leaves old bytes after new ones. When these
/// would make the record, the owner refuses the write before its first byte.
#[test]
#[cfg(target_os = "linux")]
fn a_cut_write_makes_no_super_journal() -> io::Result<()> {
    use nix::{
        fcntl::{FcntlArg, SealFlag, fcntl},
        sys::memfd::{MFdFlags, memfd_create},
    };
    let record = super_journal(b"/etc/victim").concat();
    let (new, old) = record.split_at(20);
    for old in [old, &[7; 11]] {
        // Its first page takes a write; the second one would grow the file.
        let file = File::from(memfd_create(c"journal", MFdFlags::MFD_ALLOW_SEALING)?);
        file.write_all_at(&[&[7; 4096][..], old].concat(), 0)?;
        fcntl(&file, FcntlArg::F_ADD_SEALS(SealFlag::F_SEAL_GROW))?;
        let slots = vec![(file.try_clone()?, GrantMode::ReadWrite)];
        let (_owner, lanes) = Owner::with_journals(G, slots, [0].into())?;
        let slot = Client::new(G, lanes, vec![GrantMode::ReadWrite])?.slot(0)?;
        let h = open(&slot, 2)?;
        let bytes = [&vec![0; 4096 - new.len()][..], new, &[0; 4096]].concat();
        let wrote = write(&slot, h, 0, &bytes);
        if old.ends_with(&MAGIC) {
            refused(wrote.unwrap_err());
            assert_eq!(witness(&file)[..4096], [7; 4096]);
        } else {
            assert_eq!(wrote?, 4096);
            assert_eq!(witness(&file)[..4096], bytes[..4096]);
        }
        assert_eq!(slot.size()?, 4096 + old.len() as u64);
    }
    Ok(())
}

/// The owner checks a journal write whole, before any byte of it is on the
/// host: a full disk or the end of the owner can stop between two parts.
#[test]
fn a_journal_write_is_checked_before_its_first_byte() -> io::Result<()> {
    let file = tempfile::tempfile()?;
    let slots = vec![(file.try_clone()?, GrantMode::ReadWrite)];
    let (_owner, (mut ctrl, mut data)) = Owner::with_journals(G, slots, [0].into())?;
    ctrl.set_read_timeout(Some(Duration::from_secs(5)))?;
    skip_hello(&mut ctrl, &[2])?;
    request(&mut ctrl, G, [1, 2, 0, 0, 0, 0, 2])?;
    let (_, _, _, h) = reply(&mut ctrl)?;
    // A header in two parts, cut after its magic.
    request(&mut ctrl, G, [2, 4, 0, h, 0, 512, 0])?;
    assert_eq!(reply(&mut ctrl)?, (G, 2, 0, 0));
    data.write_all(&MAGIC)?;
    std::thread::sleep(Duration::from_millis(100));
    assert!(witness(&file).is_empty());
    data.write_all(&[9; 504])?;
    assert_eq!(reply(&mut ctrl)?, (G, 2, 0, 512));
    assert_eq!(witness(&file).len(), 512);
    // More than the largest FUSE write is refused before its bytes.
    let most = 1 << 20;
    request(&mut ctrl, G, [3, 4, 0, h, 0, most + 1, 0])?;
    assert_eq!(reply(&mut ctrl)?, (G, 3, libc::EFBIG as u64, 0));
    request(&mut ctrl, G, [4, 4, 0, h, 512, most, 0])?;
    assert_eq!(reply(&mut ctrl)?, (G, 4, 0, 0));
    data.write_all(&vec![1; most as usize])?;
    assert_eq!(reply(&mut ctrl)?, (G, 4, 0, most));
    Ok(())
}

/// A regular file whose `fsync` fails (EINVAL).
#[cfg(target_os = "linux")]
fn cannot_sync() -> io::Result<File> {
    File::options()
        .read(true)
        .write(true)
        .open("/proc/self/coredump_filter")
}

/// A truncate clears the host's set-ID bits, as a write does.
#[test]
fn a_truncate_clears_set_id_bits() -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let (owner, files, mut call) = raw_owner()?;
    files[1].set_permissions(std::fs::Permissions::from_mode(0o6775))?;
    assert_eq!(call([6, 1, 0, 0, 0, 0]), (0, 0));
    let mode = files[1].metadata()?.permissions().mode();
    assert_eq!(mode & 0o7777, 0o775);
    owner.revoke()?;
    owner.drain()
}

#[test]
fn stale_generation_cannot_open_a_file() -> io::Result<()> {
    let (owner, (mut ctrl, _data)) =
        Owner::new(G, vec![(tempfile::tempfile()?, GrantMode::ReadWrite)])?;
    ctrl.set_read_timeout(Some(Duration::from_secs(5)))?;
    skip_hello(&mut ctrl, &[2])?;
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
    skip_hello(&mut ctrl, &[2])?;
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

/// Waits until the owner's service ends on its own (no revoke or drain).
fn ended_by_itself(owner: &Owner) {
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while !owner.ended_by_itself() {
        assert!(std::time::Instant::now() < until, "service still running");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_lanes_ending_after_the_peers_proof_are_no_loss() -> io::Result<()> {
    for proven in [false, true] {
        let (owner, (ctrl, data)) = Owner::new(G, vec![])?;
        let proof = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = proof.clone();
        owner.end_when(move || seen.load(std::sync::atomic::Ordering::SeqCst))?;
        // One proof per generation.
        assert_eq!(
            owner.end_when(|| true).unwrap_err().raw_os_error(),
            Some(libc::EBUSY)
        );
        proof.store(proven, std::sync::atomic::Ordering::SeqCst);
        drop((ctrl, data));
        ended_by_itself(&owner);
        // Before the proof, the end of the lanes is the peer's loss.
        assert_eq!(*owner.failure_signal().borrow(), !proven);
        owner.drain()?;
    }
    Ok(())
}

/// The peer's proof covers only the end of the lanes: a request of another
/// generation, or out of sequence, read after it is still a loss.
#[test]
fn a_broken_request_after_the_peers_proof_is_still_a_loss() -> io::Result<()> {
    for (generation, seq) in [([1; 32], 1), (G, 2)] {
        let (owner, (mut ctrl, data)) = Owner::new(G, vec![])?;
        owner.end_when(|| true)?;
        skip_hello(&mut ctrl, &[])?;
        request(&mut ctrl, generation, [seq, 1, 0, 0, 0, 0, 0])?;
        ended_by_itself(&owner);
        assert!(*owner.failure_signal().borrow(), "seq {seq}");
        drop((ctrl, data));
        owner.drain()?;
    }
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

#[tokio::test]
async fn data_loss_revokes_even_with_incomplete_control() -> io::Result<()> {
    for partial in [false, true] {
        for half in [false, true] {
            let (owner, (mut ctrl, data)) =
                Owner::new(G, vec![(tempfile::tempfile()?, GrantMode::ReadOnly)])?;
            skip_hello(&mut ctrl, &[0])?;
            let mut loss = owner.failure_signal();
            if partial {
                ctrl.write_all(&G[..13])?;
            }
            let kept = if half {
                // Before the shutdown: macOS refuses socket options after it.
                data.set_read_timeout(Some(Duration::from_secs(5)))?;
                data.shutdown(std::net::Shutdown::Write)?;
                Some(data)
            } else {
                drop(data);
                None
            };
            tokio::time::timeout(Duration::from_secs(5), loss.changed())
                .await
                .unwrap()
                .unwrap();
            assert!(*loss.borrow());
            // The owner's end reaches a half-closed peer too (macOS: a
            // SHUT_RDWR after the peer's SHUT_WR shuts nothing there).
            if let Some(mut data) = kept {
                use std::io::Read;
                let mut byte = [0; 1];
                assert_eq!(data.read(&mut byte)?, 0, "no EOF from the owner");
            }
            assert!(closed(
                request(&mut ctrl, G, [1, 2, 0, 0, 0, 0, 0])
                    .and_then(|()| reply(&mut ctrl))
                    .unwrap_err()
            ));
            owner.drain()?;
            assert!(*owner.failure_signal().borrow());
        }
    }
    Ok(())
}

fn record(ctrl: &mut UnixStream, seq: u64, status: u64, value: u64) -> io::Result<()> {
    ctrl.write_all(&G)?;
    for word in [seq, status, value] {
        ctrl.write_all(&word.to_le_bytes())?;
    }
    Ok(())
}

#[test]
fn terminal_read_errno_preserves_only_unambiguous_wire() -> io::Result<()> {
    for case in ["clean", "pending", "sequence", "truncated"] {
        let (mut ctrl, c) = UnixStream::pair()?;
        let (mut data, d) = UnixStream::pair()?;
        ctrl.set_read_timeout(Some(Duration::from_secs(5)))?;
        c.set_read_timeout(Some(Duration::from_secs(5)))?;
        data.set_read_timeout(Some(Duration::from_secs(5)))?;
        ctrl.write_all(&hello(G, &[0, 0]))?;
        // Another copy of the client's lanes (the boot owner's) never hides
        // a broken client from the owner.
        let _held = (c.try_clone()?, d.try_clone()?);
        let client = Client::new(G, (c, d), vec![GrantMode::ReadOnly; 2])?;
        let peer = std::thread::spawn(move || -> io::Result<()> {
            let mut req = [0; 88];
            ctrl.read_exact(&mut req)?;
            record(&mut ctrl, 1, 0, 0)?;
            if case == "pending" {
                data.write_all(b"x")?;
            }
            if case == "truncated" {
                return ctrl.write_all(&G);
            }
            record(
                &mut ctrl,
                if case == "sequence" { 2 } else { 1 },
                libc::EINVAL as u64,
                0,
            )?;
            if case == "clean" {
                ctrl.read_exact(&mut req)?;
                let word = |at| u64::from_le_bytes(req[at..at + 8].try_into().unwrap());
                assert_eq!((word(32), word(40), word(48)), (2, 3, 1));
                record(&mut ctrl, 2, 0, 0)?;
                data.write_all(b"slot B")?;
                record(&mut ctrl, 2, 0, 6)?;
            } else {
                assert_eq!(ctrl.read(&mut req)?, 0);
                assert_eq!(data.read(&mut req)?, 0);
            }
            Ok(())
        });
        let err = read(&client.slot(0)?, 1, 0, 1).unwrap_err();
        if case == "clean" {
            assert_eq!(err.raw_os_error(), Some(libc::EINVAL));
            assert_eq!(read(&client.slot(1)?, 2, 0, 8)?, b"slot B");
        } else {
            assert_eq!(err.raw_os_error(), Some(libc::EIO));
            assert!(client.slot(1)?.size().is_err());
        }
        peer.join().unwrap()?;
    }
    Ok(())
}

/// The owner states every slot's mode first: the manifest's modes must be
/// exactly these, a count from argv takes them, and nothing else is a hello.
#[test]
fn the_owner_states_every_slots_mode_before_any_request() -> io::Result<()> {
    use GrantMode::{ReadOnly, ReadWrite};
    let slots = || -> io::Result<_> {
        Ok(vec![
            (tempfile::tempfile()?, ReadOnly),
            (tempfile::tempfile()?, ReadWrite),
        ])
    };
    let (owner, lanes) = Owner::new(G, slots()?)?;
    let client = Client::from_owner(G, lanes, 2)?;
    assert!(client.slot(0)?.read_only() && !client.slot(1)?.read_only());
    assert_eq!(client.slot(1)?.size()?, 0);
    owner.drain()?;
    for (modes, refused) in [
        (vec![ReadOnly, ReadWrite], None),
        (vec![ReadWrite, ReadOnly], Some(libc::EACCES)),
        (vec![ReadOnly], Some(libc::EACCES)),
        (vec![ReadOnly; 3], Some(libc::EACCES)),
    ] {
        let (owner, lanes) = Owner::new(G, slots()?)?;
        let opened = Client::new(G, lanes, modes.clone());
        assert_eq!(
            opened.err().and_then(|e| e.raw_os_error()),
            refused,
            "{modes:?}"
        );
        drop(owner);
    }
    let (owner, lanes) = Owner::new(G, slots()?)?;
    let other = Client::from_owner([1; 32], lanes, 2);
    assert_eq!(
        other.err().and_then(|e| e.raw_os_error()),
        Some(libc::EPROTO)
    );
    drop(owner);
    for frame in [
        [&b"EFH2"[..], &G, &1u64.to_le_bytes(), &[0]].concat(),
        hello(G, &[1]),
        hello(G, &[3]),
    ] {
        let (mut ctrl, c) = UnixStream::pair()?;
        let (_data, d) = UnixStream::pair()?;
        ctrl.write_all(&frame)?;
        let opened = Client::from_owner(G, (c, d), 1);
        assert_eq!(
            opened.err().and_then(|e| e.raw_os_error()),
            Some(libc::EPROTO)
        );
    }
    Ok(())
}

/// No count cap: an owner of 50 000 slots states them all. It holds one
/// descriptor per slot; a host that cannot hold them skips this (the
/// refusal is `reserve_descriptors`'s own test).
/// Runs `name` alone in a fresh test process, so its descriptors do not
/// push another test's above the VMM's bound (2048). True in that process.
fn alone(name: &str) -> bool {
    if std::env::var("EXACT_FILE_CASE").as_deref() == Ok(name) {
        return true;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .env("EXACT_FILE_CASE", name)
        .args([
            "--exact",
            &format!("{}::{name}", module_path!().split_once("::").unwrap().1),
            "--nocapture",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    false
}

#[test]
fn an_owner_of_50k_slots_states_every_mode() -> io::Result<()> {
    if !alone("an_owner_of_50k_slots_states_every_mode") {
        return Ok(());
    }
    if super::reserve_descriptors(50_000).is_err() {
        return Ok(());
    }
    let file = tempfile::tempfile()?;
    let access: Vec<u8> = (0..50_000)
        .map(|i| if i % 64 == 0 { 2 } else { 0 })
        .collect();
    let slots = access
        .iter()
        .map(|&a| {
            let mode = if a == 2 {
                GrantMode::ReadWrite
            } else {
                GrantMode::ReadOnly
            };
            Ok((file.try_clone()?, mode))
        })
        .collect::<io::Result<Vec<_>>>()?;
    let (owner, (mut ctrl, _data)) = Owner::new(G, slots)?;
    ctrl.set_read_timeout(Some(Duration::from_secs(5)))?;
    skip_hello(&mut ctrl, &access)?;
    owner.drain()
}

/// The VMM's client takes the owner's hello and nothing more: a byte queued
/// after it, or an owner that hung up, is no lane.
#[test]
fn the_vmms_client_needs_a_quiet_live_owner_after_the_hello() -> io::Result<()> {
    for case in ["quiet", "more", "gone"] {
        let (mut ctrl, c) = UnixStream::pair()?;
        let (data, d) = UnixStream::pair()?;
        ctrl.write_all(&hello(G, &[0]))?;
        match case {
            "more" => ctrl.write_all(b"x")?,
            "gone" => drop(
                ctrl.try_clone()
                    .map(|s| s.shutdown(std::net::Shutdown::Both))?,
            ),
            _ => (),
        }
        let opened = Client::new(G, (c, d), vec![GrantMode::ReadOnly]);
        assert_eq!(opened.is_ok(), case == "quiet", "{case}");
        drop((ctrl, data));
    }
    Ok(())
}
