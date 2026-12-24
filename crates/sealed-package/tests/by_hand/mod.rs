//! The format written a second time, from the README and not from the code:
//! what the crate seals opens here, what is sealed here opens there, and a
//! sender who lies is made with it.
#![allow(dead_code)]

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key};
use hpke::{
    Deserializable, Kem as _, OpModeR, OpModeS, Serializable, aead::AesGcm256, kdf::HkdfSha256,
    kem::X25519HkdfSha256 as Kem, single_shot_open, single_shot_seal,
};
use iii_sealed_package::{Incoming, Opened, PublicKey, Refused, SecretKey, unseal};

pub const INFO: &[u8] = b"iii-sealed-package-v1";
pub const HEAD: usize = 98;
/// Header, one-time key, sealed key and kind.
pub const BEFORE: usize = HEAD + 32 + 48 + 16;
pub const BLOCK: usize = 65_536;

/// Two engines and a stranger.
pub const A: [u8; 32] = [0xa1; 32];
pub const B: [u8; 32] = [0xb2; 32];
pub const C: [u8; 32] = [0xc3; 32];

pub fn secret(key: [u8; 32]) -> SecretKey {
    SecretKey::from_bytes(&key)
}

pub fn public(key: [u8; 32]) -> PublicKey {
    *secret(key).public()
}

/// Bytes that are the same nowhere in two blocks.
pub fn content(size: usize) -> Vec<u8> {
    (0..size)
        .map(|at| (at % 251) as u8 ^ (at / 65_536) as u8)
        .collect()
}

/// A package to be, with everything a sender may say of it.
#[derive(Clone)]
pub struct Made {
    pub magic: [u8; 8],
    pub version: u16,
    pub id: [u8; 16],
    pub from: [u8; 32],
    pub to: [u8; 32],
    pub size: u64,
    pub key: [u8; 32],
    pub kind: [u8; 16],
    pub info: Vec<u8>,
    /// Which number, whether it says that it is the last, and what it has.
    pub blocks: Vec<(u64, bool, Vec<u8>)>,
}

impl Made {
    pub fn of(content: &[u8]) -> Self {
        let mut kind = [0; 16];
        kind[..6].copy_from_slice(b"canvas");
        let parts: Vec<&[u8]> = match content.is_empty() {
            true => vec![content],
            false => content.chunks(BLOCK).collect(),
        };
        let last = parts.len() - 1;
        let blocks = parts.iter().enumerate();
        Self {
            magic: *b"iii-seal",
            version: 1,
            id: [0x1d; 16],
            from: *public(A).as_bytes(),
            to: *public(B).as_bytes(),
            size: content.len() as u64,
            key: [0x4b; 32],
            kind,
            info: INFO.to_vec(),
            blocks: blocks
                .map(|(at, part)| (at as u64, at == last, part.to_vec()))
                .collect(),
        }
    }

    pub fn header(&self) -> Vec<u8> {
        let mut head = self.magic.to_vec();
        head.extend(self.version.to_be_bytes());
        head.extend(self.id);
        head.extend(self.from);
        head.extend(self.to);
        head.extend(self.size.to_be_bytes());
        head
    }

    /// Sealed with A's key, whatever the header says.
    pub fn sealed(&self) -> Vec<u8> {
        let head = self.header();
        let key = <Kem as hpke::Kem>::PrivateKey::from_bytes(&A).unwrap();
        let public = Kem::sk_to_pk(&key);
        let to = <Kem as hpke::Kem>::PublicKey::from_bytes(&self.to).unwrap();
        let held = [&self.key[..], &self.kind[..]].concat();
        let who = OpModeS::Auth((key, public));
        let (enc, sealed) =
            single_shot_seal::<AesGcm256, HkdfSha256, Kem>(&who, &to, &self.info, &held, &head)
                .unwrap();
        let mut package = head;
        package.extend(enc.to_bytes());
        package.extend(sealed);
        for (at, last, content) in &self.blocks {
            package.extend(block(&self.key, *at, *last, content));
        }
        package
    }
}

pub fn number(at: u64, last: bool) -> [u8; 12] {
    let mut nonce = [0; 12];
    nonce[3..11].copy_from_slice(&at.to_be_bytes());
    nonce[11] = u8::from(last);
    nonce
}

fn block(key: &[u8; 32], at: u64, last: bool, content: &[u8]) -> Vec<u8> {
    let cipher = Aes256Gcm::new(&Key::<Aes256Gcm>::from(*key));
    cipher.encrypt(&number(at, last).into(), content).unwrap()
}

/// The kind and the content of a package that is good.
pub fn read(package: &[u8], me: [u8; 32]) -> (Vec<u8>, Vec<u8>) {
    let (head, rest) = package.split_at(HEAD);
    let (enc, rest) = rest.split_at(32);
    let (sealed, mut rest) = rest.split_at(64);
    let me = <Kem as hpke::Kem>::PrivateKey::from_bytes(&me).unwrap();
    let from = <Kem as hpke::Kem>::PublicKey::from_bytes(&head[26..58]).unwrap();
    let enc = <Kem as hpke::Kem>::EncappedKey::from_bytes(enc).unwrap();
    let who = OpModeR::Auth(from);
    let held = single_shot_open::<AesGcm256, HkdfSha256, Kem>(&who, &me, &enc, INFO, sealed, head)
        .unwrap();
    let (key, kind) = held.split_at(32);
    let cipher = Aes256Gcm::new(&Key::<Aes256Gcm>::try_from(key).unwrap());
    let mut content = Vec::new();
    for at in 0.. {
        let length = rest.len().min(BLOCK + 16);
        let (block, more) = rest.split_at(length);
        let last = more.is_empty();
        content.extend(cipher.decrypt(&number(at, last).into(), block).unwrap());
        if last {
            break;
        }
        rest = more;
    }
    let size = u64::from_be_bytes(head[90..98].try_into().unwrap());
    assert_eq!(size, content.len() as u64);
    (
        kind.iter().copied().take_while(|c| *c != 0).collect(),
        content,
    )
}

/// As B opens what A sent.
pub fn open(package: &[u8]) -> Result<Opened, Refused> {
    let incoming: Incoming<&[u8]> = unseal(package, &secret(B), &public(A))?;
    incoming.open(1 << 30, &std::env::temp_dir())
}
