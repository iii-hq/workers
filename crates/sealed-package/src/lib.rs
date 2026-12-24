//! A file sealed by one engine for one other. It is written and read as a
//! stream, and nothing of it is handed over before its last block is checked.
//! What it promises, what it doesn't, and every byte of it are in the README.

mod header;
mod key;
mod open;
mod seal;

pub use header::{BLOCK, Header, Kind, sealed_size};
pub use key::{BadKey, PublicKey, SecretKey};
pub use open::{Incoming, Opened, Refused, unseal};
pub use seal::{NotSealed, seal};

use hpke::{aead::AesGcm256, kdf::HkdfSha256, kem::X25519HkdfSha256};

type Kem = X25519HkdfSha256;
type Kdf = HkdfSha256;
type Seal = AesGcm256;

/// What the seal is for: no other use of the same keys opens as this one.
const INFO: &[u8] = b"iii-sealed-package-v1";
/// Of each cipher's tag.
const TAG: usize = 16;
/// The sender's one-time key.
const ENC: usize = 32;
/// Of the blocks.
const KEY: usize = 32;
/// What the seal holds: the key of the blocks, and the kind.
const HELD: usize = KEY + header::KIND;

/// The number a block is ciphered with: which one it is, from 0, in eleven
/// bytes, and 1 for the last one. A block somewhere else doesn't open.
fn nonce(index: u64, last: bool) -> [u8; 12] {
    let mut nonce = [0; 12];
    nonce[3..11].copy_from_slice(&index.to_be_bytes());
    nonce[11] = u8::from(last);
    nonce
}
