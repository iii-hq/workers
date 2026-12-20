//! The references a channel knows an item by.

use sha2::{Digest, Sha256};

/// 256 random bits: two version-4 UUIDs through SHA-256.
pub fn random_bytes() -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(uuid::Uuid::new_v4().as_bytes());
    hash.update(uuid::Uuid::new_v4().as_bytes());
    hash.finalize().into()
}

/// `r_` and 128 random bits in hex: what a channel knows an item by.
pub fn new_item_ref() -> String {
    let bytes = random_bytes();
    let hex: String = bytes[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("r_{hex}")
}
