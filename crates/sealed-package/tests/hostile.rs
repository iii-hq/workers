//! Packages somebody changed, and packages whose own sender lies. None of them
//! hands over a byte.

mod by_hand;

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicUsize, Ordering};

use by_hand::*;
use iii_sealed_package::{Header, Kind, Refused, seal, unseal};

fn why(package: &[u8]) -> String {
    match open(package) {
        Ok(opened) => format!("OPENED {:?}", opened.header()),
        Err(refused) => format!("{refused:?}"),
    }
}

/// Runs `check` on 0..count, on every core: there are many of them.
fn each(count: usize, check: impl Fn(usize) + Sync) {
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    if at >= count {
                        break;
                    }
                    check(at);
                }
            });
        }
    });
}

#[test]
fn every_bit_of_a_package_counts() {
    let package = Made::of(b"Pay with Pix").sealed();
    assert!(open(&package).is_ok());
    each(package.len() * 8, |bit| {
        let mut changed = package.clone();
        changed[bit / 8] ^= 1 << (bit % 8);
        assert!(
            open(&changed).is_err(),
            "bit {} of byte {}",
            bit % 8,
            bit / 8
        );
    });
}

#[test]
fn every_byte_of_every_block_counts() {
    let package = Made::of(&content(BLOCK + 300)).sealed();
    assert!(open(&package).is_ok());
    each(package.len(), |at| {
        let mut changed = package.clone();
        changed[at] ^= 0x40;
        assert!(open(&changed).is_err(), "byte {at}");
    });
}

#[test]
fn a_package_cut_anywhere_is_refused() {
    let short = Made::of(b"Pay with Pix").sealed();
    for length in 0..short.len() {
        let said = why(&short[..length]);
        let expected = if length < 8 { "NoPackage" } else { "Cut" };
        assert_eq!(said, expected, "{length}");
    }
    // At each border of a block and right beside it. Without its last block the
    // one before it doesn't say that it is the last.
    let long = Made::of(&content(3 * BLOCK + 5)).sealed();
    for block in 0..=3 {
        let border = BEFORE + block * (BLOCK + 16);
        for length in [border - 1, border, border + 1] {
            assert_eq!(why(&long[..length]), "Cut", "{length}");
        }
    }
    let more = [&long[..], &[0]].concat();
    assert_eq!(why(&more), "GoesOn");
    let twice = [&long[..], &long[..]].concat();
    assert_eq!(why(&twice), "GoesOn");
}

#[test]
fn a_block_opens_only_in_its_place() {
    let package = Made::of(&content(4 * BLOCK)).sealed();
    let (before, blocks) = package.split_at(BEFORE);
    let blocks: Vec<&[u8]> = blocks.chunks(BLOCK + 16).collect();
    let with = |order: &[usize]| {
        let blocks = order.iter().map(|at| blocks[*at]);
        std::iter::once(before)
            .chain(blocks)
            .collect::<Vec<_>>()
            .concat()
    };
    assert!(open(&with(&[0, 1, 2, 3])).is_ok());
    for (order, refused) in [
        (&[1, 0, 2, 3][..], "Block(0)"),
        (&[0, 2, 1, 3], "Block(1)"),
        (&[0, 1, 3, 2], "Block(2)"),
        (&[0, 0, 2, 3], "Block(1)"),
        (&[0, 1, 1, 3], "Block(2)"),
        (&[0, 1, 2, 2], "Block(3)"),
        (&[0, 2, 3], "Block(1)"),
        (&[1, 2, 3], "Block(0)"),
        (&[0, 1, 2], "Cut"),
        (&[0, 1, 2, 3, 3], "GoesOn"),
    ] {
        assert_eq!(why(&with(order)), refused, "{order:?}");
    }
}

#[test]
fn a_block_of_another_package_doesnt_open() {
    let mut other = Made::of(&content(3 * BLOCK));
    other.key = [0x4c; 32];
    let (one, other) = (Made::of(&content(3 * BLOCK)).sealed(), other.sealed());
    for block in 0..3 {
        let at = BEFORE + block * (BLOCK + 16);
        let mut mixed = one.clone();
        mixed[at..at + BLOCK + 16].copy_from_slice(&other[at..at + BLOCK + 16]);
        assert_eq!(why(&mixed), format!("Block({block})"));
    }
    // Nor its seal under this header, nor its blocks under this seal.
    let with_seal = [&one[..HEAD], &other[HEAD..]].concat();
    assert!(open(&with_seal).is_ok(), "the header of both is the same");
    let mut other = Made::of(&content(3 * BLOCK));
    other.id = [0x1e; 16];
    let with_seal = [&one[..HEAD], &other.sealed()[HEAD..]].concat();
    assert_eq!(why(&with_seal), "Seal");
}

#[test]
fn only_the_engine_it_is_for_opens_it() {
    let package = Made::of(b"x").sealed();
    let as_who = |me, from| unseal(&package[..], &secret(me), &public(from)).err();
    assert!(as_who(B, A).is_none());
    assert!(matches!(as_who(C, A), Some(Refused::NotForThisKey)));
    // With their key written over B's in the header, too.
    let mut readdressed = package.clone();
    readdressed[58..90].copy_from_slice(public(C).as_bytes());
    let opened = unseal(&readdressed[..], &secret(C), &public(A)).err();
    assert!(matches!(opened, Some(Refused::Seal)));
    // Its own sender can't open it, nor say it back as if B had sent it.
    assert!(matches!(as_who(A, B), Some(Refused::NotForThisKey)));
    let mut back = package.clone();
    back[26..58].copy_from_slice(public(B).as_bytes());
    back[58..90].copy_from_slice(public(A).as_bytes());
    let opened = unseal(&back[..], &secret(A), &public(B)).err();
    assert!(matches!(opened, Some(Refused::Seal)));
}

#[test]
fn only_who_has_the_senders_key_sends_as_them() {
    let package = Made::of(b"x").sealed();
    let from_c = unseal(&package[..], &secret(B), &public(C)).err();
    assert!(matches!(from_c, Some(Refused::NotFromThatKey)));
    // C says that they are A, and A says that they are C.
    let mut as_a = Vec::new();
    seal(
        Kind::Canvas,
        (&secret(C), &public(B)),
        1,
        &b"x"[..],
        &mut as_a,
    )
    .unwrap();
    as_a[26..58].copy_from_slice(public(A).as_bytes());
    assert_eq!(why(&as_a), "Seal");
    let mut as_c = Made::of(b"x");
    as_c.from = *public(C).as_bytes();
    let as_c = as_c.sealed();
    let opened = unseal(&as_c[..], &secret(B), &public(C)).err();
    assert!(matches!(opened, Some(Refused::Seal)));
}

/// With one of these as a key, the two sides agree on a secret that anybody
/// can work out: whoever says that this is their key could be anybody.
#[test]
fn a_key_that_makes_no_secret_is_nobodys() {
    let mut one = [0; 32];
    one[0] = 1;
    // p - 1, p and p + 1.
    let near = |by: u8| {
        let mut key = [0xff; 32];
        (key[0], key[31]) = (by, 0x7f);
        key
    };
    for weak in [[0; 32], one, near(0xec), near(0xed), near(0xee)] {
        let weak = iii_sealed_package::PublicKey::from_bytes(weak);
        let sealed = seal(
            Kind::Canvas,
            (&secret(A), &weak),
            0,
            io::empty(),
            io::sink(),
        );
        assert!(sealed.is_err(), "{weak:?}");
        let mut from_nobody = Made::of(b"x");
        from_nobody.from = *weak.as_bytes();
        let opened = unseal(&from_nobody.sealed()[..], &secret(B), &weak).err();
        assert!(matches!(opened, Some(Refused::Seal)), "{weak:?}");
        // As the one-time key.
        let mut package = Made::of(b"x").sealed();
        package[HEAD..HEAD + 32].copy_from_slice(weak.as_bytes());
        assert_eq!(why(&package), "Seal", "{weak:?}");
    }
}

#[test]
fn a_seal_for_something_else_isnt_one() {
    let mut made = Made::of(b"x");
    made.info = b"iii-fleet-chat-v1".to_vec();
    assert_eq!(why(&made.sealed()), "Seal");
}

/// Its sender is who they say, and lies about how much there is.
#[test]
fn a_size_that_lies_is_refused() {
    let lie = |size: u64, content: &[u8]| {
        let mut made = Made::of(content);
        made.size = size;
        why(&made.sealed())
    };
    assert_eq!(lie(13, b"Pay with Pix"), "Cut");
    assert_eq!(lie(11, b"Pay with Pix"), "Block(0)");
    assert_eq!(lie(0, b"Pay with Pix"), "Block(0)");
    let long = content(2 * BLOCK);
    assert_eq!(
        lie(BLOCK as u64, &long),
        "Block(0)",
        "the first says that it isn't the last"
    );
    assert_eq!(
        lie(3 * BLOCK as u64, &long),
        "Block(1)",
        "the second says that it is"
    );
    assert_eq!(lie(1 << 30, &long), "Block(1)");
    assert!(lie((1 << 30) + 1, &long).starts_with("TooBig"));
    assert!(lie(u64::MAX, &long).starts_with("TooBig"));
}

/// Blocks that are A's own, and don't end where the last one is.
#[test]
fn the_last_block_is_the_last() {
    let made = |marks: &[bool]| {
        let mut made = Made::of(&content(marks.len() * BLOCK));
        for (block, last) in made.blocks.iter_mut().zip(marks) {
            block.1 = *last;
        }
        why(&made.sealed())
    };
    assert_eq!(made(&[false, false]), "Block(1)", "none is");
    assert_eq!(made(&[true, true]), "Block(0)", "two are");
    assert_eq!(made(&[true, false]), "Block(0)", "another is");
    assert!(made(&[false, true]).starts_with("OPENED"));
}

/// It isn't even read: what it says of its size is enough.
#[test]
fn a_package_over_the_limit_stops_before_its_first_block() {
    struct Counts<R>(R, usize);
    impl<R: Read> Read for Counts<R> {
        fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
            let read = self.0.read(into)?;
            self.1 += read;
            Ok(read)
        }
    }
    let package = Made::of(&content(2 * BLOCK)).sealed();
    let mut counts = Counts(&package[..], 0);
    let incoming = unseal(&mut counts, &secret(B), &public(A)).unwrap();
    let refused = incoming.open(2 * BLOCK as u64 - 1, &std::env::temp_dir());
    assert!(matches!(
        refused,
        Err(Refused::TooBig {
            size: 131_072,
            most: 131_071
        })
    ));
    assert_eq!(counts.1, BEFORE);
}

#[test]
fn a_kind_this_version_doesnt_know_is_named_and_not_read() {
    let of = |kind: &[u8]| {
        let mut made = Made::of(b"x");
        made.kind = [0; 16];
        made.kind[..kind.len()].copy_from_slice(kind);
        // No block of it is there to be read.
        made.blocks.clear();
        match open(&made.sealed()).unwrap_err() {
            Refused::UnknownKind(name) => name,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(of(b"poll"), "poll");
    assert_eq!(of(b"a-kind-of-16-let"), "a-kind-of-16-let");
    assert_eq!(of(b"canvas2"), "canvas2");
    // What isn't a name gets into no message.
    for bad in [
        &b""[..],
        b"Canvas",
        b"<b>x",
        b"a b",
        b"canvas\0x",
        b"\xff\xfe",
        b"\x1b[2J",
    ] {
        assert_eq!(of(bad), "?", "{bad:?}");
    }
    let refused = Refused::UnknownKind("poll".into()).to_string();
    assert!(refused.contains("\"poll\""), "{refused}");
}

#[test]
fn what_isnt_a_package_of_this_version_says_so() {
    for other in [
        &b""[..],
        b"iii",
        b"PK\x03\x04 a zip archive",
        b"iii-seaL\0\x01",
    ] {
        assert_eq!(why(other), "NoPackage", "{other:?}");
        let read = Header::read(&mut &*other);
        assert!(matches!(read, Err(Refused::NoPackage)));
    }
    let mut later = Made::of(b"x");
    later.version = 2;
    assert_eq!(why(&later.sealed()), "Version(2)");
    // Whatever comes after it.
    assert_eq!(why(b"iii-seal\x01\x00"), "Version(256)");
}

/// The folder where the content waits has nothing in it: not after a refusal in
/// the last of its blocks, nor, but on Windows, while it is open.
#[test]
fn what_waits_to_be_checked_leaves_nothing_on_the_disk() {
    let folder = tempfile::tempdir().unwrap();
    let files = || std::fs::read_dir(folder.path()).unwrap().count();
    let content = content(40 * BLOCK);
    let mut package = Made::of(&content).sealed();
    let attempt = |package: &[u8]| {
        let incoming = unseal(package, &secret(B), &public(A)).unwrap();
        incoming.open(1 << 30, folder.path())
    };
    let mut opened = attempt(&package).unwrap();
    assert_eq!(files(), usize::from(cfg!(windows)));
    #[cfg(windows)]
    for file in std::fs::read_dir(folder.path()).unwrap() {
        let read = std::fs::read(file.unwrap().path());
        assert!(read.is_err(), "nobody else opens it");
    }
    let mut read = Vec::new();
    opened.read_to_end(&mut read).unwrap();
    assert!(read == content);
    // And once more, for who reads it twice.
    opened
        .seek(SeekFrom::Start(content.len() as u64 - 3))
        .unwrap();
    read.clear();
    opened.read_to_end(&mut read).unwrap();
    assert_eq!(read, content[content.len() - 3..]);
    drop(opened);
    *package.last_mut().unwrap() ^= 1;
    assert!(matches!(attempt(&package), Err(Refused::Block(39))));
    assert_eq!(files(), 0);
}

#[test]
fn a_disk_or_a_network_that_fails_says_what_it_said() {
    struct Fails(io::Cursor<Vec<u8>>, u64);
    impl Read for Fails {
        fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
            match self.0.position() >= self.1 {
                true => Err(io::Error::other("the cable")),
                false => {
                    let most = (self.1 - self.0.position()) as usize;
                    let size = into.len().min(most);
                    self.0.read(&mut into[..size])
                }
            }
        }
    }
    let package = Made::of(&content(BLOCK + 1)).sealed();
    for at in [
        0,
        5,
        9,
        50,
        HEAD + 1,
        BEFORE + 10,
        package.len() - 1,
        package.len(),
    ] {
        let from = Fails(io::Cursor::new(package.clone()), at as u64);
        let opened = unseal(from, &secret(B), &public(A));
        let opened = opened.and_then(|incoming| incoming.open(1 << 30, &std::env::temp_dir()));
        let refused = opened.err().unwrap();
        assert!(
            matches!(&refused, Refused::Io(error) if error.to_string() == "the cable"),
            "{at}: {refused:?}"
        );
    }
    // No folder for what has to wait on the disk.
    let package = Made::of(&content(20 * BLOCK)).sealed();
    let incoming = unseal(&package[..], &secret(B), &public(A)).unwrap();
    let refused = incoming.open(1 << 30, std::path::Path::new("/nowhere/at/all"));
    assert!(matches!(refused, Err(Refused::Io(_))));
}
