//! The format, byte by byte, against the one written by hand and against the
//! packages kept in `tests/vectors`.

mod by_hand;

use std::io::Read;

use by_hand::*;
use iii_sealed_package::{BLOCK as OURS, Header, Kind, NotSealed, seal, sealed_size, unseal};
use proptest::prelude::*;
use serde_json::{Value, json};

fn sealed(kind: Kind, content: &[u8]) -> Vec<u8> {
    let mut package = Vec::new();
    let keys = (&secret(A), &public(B));
    let header = seal(kind, keys, content.len() as u64, content, &mut package).unwrap();
    assert_eq!(header.size, content.len() as u64);
    assert_eq!(package.len() as u64, sealed_size(header.size).unwrap());
    package
}

fn all(mut package: impl Read) -> Vec<u8> {
    let mut bytes = Vec::new();
    package.read_to_end(&mut bytes).unwrap();
    bytes
}

const SIZES: [usize; 8] = [0, 1, 100, OURS - 1, OURS, OURS + 1, 2 * OURS, 2 * OURS + 7];

#[test]
fn both_ways_of_writing_it_read_each_other() {
    for size in SIZES {
        let content = content(size);
        for kind in Kind::ALL {
            let package = sealed(kind, &content);
            let (told, read) = read(&package, B);
            assert_eq!(told, kind.name().as_bytes());
            assert!(read == content, "{size}");
        }
        let opened = open(&Made::of(&content).sealed()).unwrap();
        assert_eq!(opened.kind(), Kind::Canvas);
        assert_eq!(opened.header().size, size as u64);
        assert!(all(opened) == content, "{size}");
    }
}

#[test]
fn a_package_is_new_each_time() {
    let (one, two) = (
        sealed(Kind::Notes, b"Larger"),
        sealed(Kind::Notes, b"Larger"),
    );
    let read = |package: &[u8]| Header::read(&mut &*package).unwrap();
    let (first, second) = (read(&one), read(&two));
    assert_ne!(first.id, second.id);
    assert_eq!((first.from, first.to), (public(A), public(B)));
    assert_eq!(first.id().len(), 32);
    // Nor are the key, the one-time key or the words of one in the other.
    assert!(
        one[HEAD..]
            .chunks(16)
            .zip(two[HEAD..].chunks(16))
            .all(|(a, b)| a != b)
    );
}

/// Whoever carries it is told neither what it is nor what is in it.
#[test]
fn nothing_but_the_header_is_in_clear() {
    let words = b"The words of a person, long enough to be found";
    for kind in Kind::ALL {
        let package = sealed(kind, words);
        let has = |part: &[u8]| package.windows(part.len()).any(|there| there == part);
        assert!(!has(kind.name().as_bytes()), "{kind}");
        assert!(words.chunks_exact(8).all(|part| !has(part)));
    }
    let lengths = Kind::ALL.map(|kind| sealed(kind, words).len());
    assert!(lengths.iter().all(|length| *length == lengths[0]));
}

#[test]
fn a_content_has_the_size_that_was_said() {
    let attempt = |said: u64, content: &[u8]| {
        let mut package = Vec::new();
        let made = seal(
            Kind::Canvas,
            (&secret(A), &public(B)),
            said,
            content,
            &mut package,
        );
        (made, package)
    };
    for (said, size, is_more) in [(10, 9, false), (10, 11, true), (0, 1, true), (1, 0, false)] {
        let (made, package) = attempt(said, &content(size));
        let Err(NotSealed::Size { said: told, more }) = made else {
            panic!("{said} for {size}: {made:?}");
        };
        assert_eq!((told, more), (said, is_more));
        // What was written by then is no package.
        assert!(open(&package).is_err(), "{said} for {size}");
    }
    let block = OURS as u64;
    assert_eq!(sealed_size(0).unwrap(), (BEFORE + 16) as u64);
    assert_eq!(sealed_size(block).unwrap(), BEFORE as u64 + block + 16);
    assert_eq!(
        sealed_size(block + 1).unwrap(),
        BEFORE as u64 + block + 1 + 32
    );
    assert!(sealed_size(u64::MAX).is_err());
}

/// The packages of `tests/vectors`, and what each one is.
fn vectors() -> Vec<(&'static str, usize)> {
    vec![
        ("empty", 0),
        ("short", 100),
        ("one-block", OURS),
        ("two-blocks", OURS + 1),
    ]
}

fn vector(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/vectors")
        .join(name)
}

#[test]
fn the_vectors_open_and_say_how() {
    let told: Value =
        serde_json::from_slice(&std::fs::read(vector("vectors.json")).unwrap()).unwrap();
    let key = |of: &str| -> [u8; 32] {
        let bytes = hex::decode(told[of]["secret"].as_str().unwrap()).unwrap();
        bytes.try_into().unwrap()
    };
    assert_eq!(told["info"].as_str().unwrap().as_bytes(), INFO);
    assert_eq!(told["packages"].as_array().unwrap().len(), vectors().len());
    for (one, (name, size)) in told["packages"].as_array().unwrap().iter().zip(vectors()) {
        assert_eq!(one["name"], name);
        let package = std::fs::read(vector(&format!("{name}.sealed"))).unwrap();
        let me = secret(key("to"));
        let from = *secret(key("from")).public();
        assert_eq!(hex::encode(from.as_bytes()), told["from"]["public"]);
        assert_eq!(hex::encode(me.public().as_bytes()), told["to"]["public"]);
        let incoming = unseal(&package[..], &me, &from).unwrap();
        assert_eq!(incoming.kind().name(), one["kind"]);
        assert_eq!(incoming.header().id(), one["id"]);
        let opened = incoming.open(1 << 20, &std::env::temp_dir()).unwrap();
        assert!(all(opened) == content(size), "{name}");
    }
}

/// `cargo test --test format -- --ignored` writes them again. Those that were
/// given to somebody else stay as they are: a change of them is a new version
/// of the format.
#[test]
#[ignore = "writes tests/vectors"]
fn writes_the_vectors() {
    let packages = (1_u8..).zip(vectors()).zip(Kind::ALL).map(|((nth, (name, size)), kind)| {
        let mut made = Made::of(&content(size));
        made.id = [nth; 16];
        made.key = [nth << 4; 32];
        made.kind = [0; 16];
        made.kind[..kind.name().len()].copy_from_slice(kind.name().as_bytes());
        let package = made.sealed();
        std::fs::write(vector(&format!("{name}.sealed")), &package).unwrap();
        json!({
            "name": name,
            "kind": kind.name(),
            "id": hex::encode(made.id),
            "size": size,
            "key": hex::encode(made.key),
            "numbers": made.blocks.iter().map(|(at, last, _)| hex::encode(number(*at, *last))).collect::<Vec<_>>(),
        })
    });
    let whose =
        |key| json!({ "secret": hex::encode(key), "public": hex::encode(public(key).as_bytes()) });
    let told = json!({
        "what": "Packages of version 1. Byte i of a content is (i % 251) xor (i / 65536).",
        "info": String::from_utf8_lossy(INFO),
        "from": whose(A),
        "to": whose(B),
        "packages": packages.collect::<Vec<_>>(),
    });
    let text = serde_json::to_string_pretty(&told).unwrap();
    std::fs::write(vector("vectors.json"), format!("{text}\n")).unwrap();
}

/// Gives a few bytes at a time, as a network does.
struct Drips<'a>(&'a [u8], usize);

impl Read for Drips<'_> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let size = into.len().min(self.1).min(self.0.len());
        let (now, later) = self.0.split_at(size);
        into[..size].copy_from_slice(now);
        self.0 = later;
        Ok(size)
    }
}

/// Anything, and more often what lies around the border of a block.
fn sizes() -> impl Strategy<Value = usize> {
    let near = (0..3_usize, 0..40_usize).prop_map(|(n, by)| (n * OURS + by).saturating_sub(20));
    prop_oneof![near, 0..3 * OURS]
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 200,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn what_goes_in_comes_out(
        size in sizes(),
        seed in any::<u8>(),
        drip in 1..100_000_usize,
        kind in 0..Kind::ALL.len(),
        (from, to) in (any::<[u8; 32]>(), any::<[u8; 32]>()),
    ) {
        let content: Vec<u8> = content(size).into_iter().map(|byte| byte ^ seed).collect();
        let (from, to) = (secret(from), secret(to));
        let mut package = Vec::new();
        let keys = (&from, to.public());
        seal(Kind::ALL[kind], keys, size as u64, Drips(&content, drip), &mut package).unwrap();
        let incoming = unseal(Drips(&package, drip), &to, from.public()).unwrap();
        prop_assert_eq!(incoming.kind(), Kind::ALL[kind]);
        let opened = incoming.open(size as u64, &std::env::temp_dir()).unwrap();
        prop_assert!(all(opened) == content);
    }
}
