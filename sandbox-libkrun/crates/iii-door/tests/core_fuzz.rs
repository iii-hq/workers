//! Mutation tests of the strict parsers (signature file, trust file, `--abi`
//! line). Each takes a good input, changes it at random (seeded, so a failure
//! repeats), and checks one property:
//!
//! - signature file and `--abi` line: an accepted input is the exact text the
//!   serializer writes for what was parsed (one text per value);
//! - trust file: an accepted input has only LF as control character, and its
//!   non-comment lines are exactly the `key`/`pin` lines of what was parsed.
//!
//! `III_DOOR_FUZZ_ITERS` raises the number of rounds (default 20000).

use iii_door::{
    KeyId, Role,
    abi::AbiLine,
    sigfile::{SignatureFile, parse_epoch},
    trust::{TrustFile, key_line, pin_line},
    verify::valid_public_key,
};

/// xorshift64*: enough to mix the mutations, no dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Bytes that sit on the edges of the formats.
const EDGE: &[u8] = b" \t\r\n\0#=+/-_0179aAfFgGzZ\x7f\xff\x80\xc3";

fn iterations() -> usize {
    std::env::var("III_DOOR_FUZZ_ITERS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(20_000)
}

/// One to three random edits: flip a bit, set an edge byte, insert, delete,
/// repeat a slice, cut the end, or swap two lines.
fn mutate(rng: &mut Rng, input: &[u8]) -> Vec<u8> {
    let mut out = input.to_vec();
    for _ in 0..=rng.below(3) {
        if out.is_empty() {
            out.push(EDGE[rng.below(EDGE.len())]);
            continue;
        }
        let at = rng.below(out.len());
        match rng.below(7) {
            0 => out[at] ^= 1 << rng.below(8),
            1 => out[at] = EDGE[rng.below(EDGE.len())],
            2 => out.insert(at, EDGE[rng.below(EDGE.len())]),
            3 => {
                out.remove(at);
            }
            4 => {
                let len = 1 + rng.below((out.len() - at).min(16));
                let slice = out[at..at + len].to_vec();
                let to = rng.below(out.len() + 1);
                out.splice(to..to, slice);
            }
            5 => out.truncate(at),
            _ => {
                let mut lines: Vec<&[u8]> = out.split_inclusive(|&c| c == b'\n').collect();
                if lines.len() > 1 {
                    let (i, j) = (rng.below(lines.len()), rng.below(lines.len()));
                    lines.swap(i, j);
                }
                out = lines.concat();
            }
        }
    }
    out
}

fn vector(name: &str) -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/vectors")
            .join(name),
    )
    .unwrap()
}

#[test]
fn an_accepted_signature_file_is_the_one_canonical_text() {
    let good = vector("payload.iii-sig");
    let mut rng = Rng(0x5eed_0001);
    let mut accepted = 0;
    for _ in 0..iterations() {
        let input = mutate(&mut rng, &good);
        if let Ok(file) = SignatureFile::parse(&input) {
            assert_eq!(
                file.to_text().as_bytes(),
                &input[..],
                "accepted a non-canonical text: {:?}",
                String::from_utf8_lossy(&input)
            );
            accepted += 1;
        }
    }
    // Some edits keep a valid file (a role or epoch digit changed): the test
    // must see both outcomes.
    assert!(accepted > 0 && accepted < iterations() / 2, "{accepted}");
}

#[test]
fn an_accepted_abi_line_is_the_one_canonical_text() {
    let good = b"iii-door 1 rev 12 epoch-min 3 keys 0123456789abcdef,fedcba9876543210\n";
    let mut rng = Rng(0x5eed_0002);
    let mut accepted = 0;
    for _ in 0..iterations() {
        let input = mutate(&mut rng, good);
        let Ok(text) = std::str::from_utf8(&input) else {
            continue;
        };
        if let Some(line) = AbiLine::parse(text) {
            assert_eq!(line.to_line(), text, "accepted a non-canonical line");
            accepted += 1;
        }
    }
    assert!(accepted > 0, "{accepted}");
}

#[test]
fn an_accepted_trust_file_has_only_canonical_lines() {
    let public = |seed: u8| {
        ed25519_dalek::SigningKey::from_bytes(&[seed; 32])
            .verifying_key()
            .to_bytes()
    };
    let good = format!(
        "# trust\n\n{}\n{}\n{}\n{}\n",
        key_line(&public(1)),
        key_line(&public(2)),
        pin_line(Role::Vmm, &[0x5a; 32]),
        pin_line(Role::Jail, &[0xa5; 32]),
    );
    let release = [iii_door::TrustedKey {
        id: KeyId::of(&public(3)),
        public: public(3),
    }];
    let mut rng = Rng(0x5eed_0003);
    let mut accepted = 0;
    // Fewer rounds: each accepted key costs two curve checks, slow in debug.
    for _ in 0..iterations() / 20 {
        let input = mutate(&mut rng, good.as_bytes());
        let Ok(trust) = TrustFile::parse(&input, &release) else {
            continue;
        };
        accepted += 1;
        let text = std::str::from_utf8(&input).expect("accepted bytes are UTF-8");
        assert!(text.is_empty() || text.ends_with('\n'));
        assert!(
            !text.bytes().any(|c| (c < b' ' && c != b'\n') || c == 0x7f),
            "accepted a control character: {text:?}"
        );
        let mut lines: Vec<String> = text
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(str::to_string)
            .collect();
        let mut parsed: Vec<String> = trust
            .keys
            .iter()
            .map(|k| key_line(&k.public))
            .chain(trust.pins.iter().map(|p| pin_line(p.role, &p.sha256)))
            .collect();
        lines.sort();
        parsed.sort();
        assert_eq!(lines, parsed, "{text:?}");
        for key in &trust.keys {
            assert!(valid_public_key(&key.public));
            assert_eq!(KeyId::of(&key.public), key.id);
            assert_ne!(key.id, release[0].id);
        }
    }
    assert!(accepted > 0, "{accepted}");
}

#[test]
fn epochs_have_one_decimal_form() {
    let mut rng = Rng(0x5eed_0004);
    for _ in 0..iterations() {
        let n = rng.next() as u32 >> rng.below(32);
        let text = n.to_string();
        assert_eq!(parse_epoch(text.as_bytes()), Some(n));
        assert_eq!(parse_epoch(format!("0{text}").as_bytes()), None);
        assert_eq!(parse_epoch(format!("+{text}").as_bytes()), None);
        assert_eq!(parse_epoch(format!("{text} ").as_bytes()), None);
        let wide = u64::from(n) + (1 << 32);
        assert_eq!(parse_epoch(wide.to_string().as_bytes()), None);
    }
}
