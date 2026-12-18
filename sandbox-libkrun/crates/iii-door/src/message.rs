//! The signed message (design section 12, replaces section 3):
//!
//! ```text
//! "iii-door/v1\0" ‖ role ‖ "\0" ‖ arch ‖ "\0" ‖ epoch (u32 big-endian, 4 bytes) ‖ sha256(payload) (32 bytes)
//! ```
//!
//! `role` is `vmm` or `jail`, `arch` is `x86_64` or `aarch64` (ASCII, no
//! terminator other than the `\0` shown). `sha256(payload)` covers the bytes
//! `[0, st_size)` of the payload descriptor (see `payload`). Ed25519 signs
//! these bytes directly (pure Ed25519, not Ed25519ph): `openssl pkeyutl -sign
//! -rawin` gives the same signature.

use crate::{arch::Arch, role::Role};

/// The fixed start of every message.
pub const MESSAGE_PREFIX: &[u8; 12] = b"iii-door/v1\0";
/// The longest message: role `jail`, arch `aarch64`.
pub const MESSAGE_MAX: usize = MESSAGE_PREFIX.len() + 4 + 1 + 7 + 1 + 4 + 32;

/// One message, on the stack.
#[derive(Clone, Copy)]
pub struct SignedMessage {
    bytes: [u8; MESSAGE_MAX],
    len: usize,
}

impl SignedMessage {
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

/// The message for `role`, `arch`, `epoch` and the payload's SHA-256.
pub fn signed_message(
    role: Role,
    arch: Arch,
    epoch: u32,
    payload_sha256: &[u8; 32],
) -> SignedMessage {
    let mut bytes = [0u8; MESSAGE_MAX];
    let mut len = 0;
    for part in [
        &MESSAGE_PREFIX[..],
        role.name().as_bytes(),
        b"\0",
        arch.name().as_bytes(),
        b"\0",
        &epoch.to_be_bytes(),
        payload_sha256,
    ] {
        bytes[len..len + part.len()].copy_from_slice(part);
        len += part.len();
    }
    SignedMessage { bytes, len }
}
