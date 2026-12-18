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

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: [u8; 32] = [0x11; 32];

    #[test]
    fn exact_bytes_for_every_role_and_arch() {
        for (role, arch, len) in [
            (Role::Vmm, Arch::X86_64, 59),
            (Role::Vmm, Arch::Aarch64, 60),
            (Role::Jail, Arch::X86_64, 60),
            (Role::Jail, Arch::Aarch64, 61),
        ] {
            let message = signed_message(role, arch, 0x0102_0304, &HASH);
            let mut expected = b"iii-door/v1\0".to_vec();
            expected.extend_from_slice(role.name().as_bytes());
            expected.push(0);
            expected.extend_from_slice(arch.name().as_bytes());
            expected.push(0);
            expected.extend_from_slice(&[1, 2, 3, 4]);
            expected.extend_from_slice(&HASH);
            assert_eq!(message.as_bytes(), &expected[..]);
            assert_eq!(message.as_bytes().len(), len);
            assert!(len <= MESSAGE_MAX);
        }
        assert_eq!(MESSAGE_MAX, 61);
    }

    #[test]
    fn the_known_message_of_the_vector() {
        let message = signed_message(Role::Jail, Arch::X86_64, 1, &[0xab; 32]);
        let hex = crate::hex::encode_lower(message.as_bytes());
        assert_eq!(
            hex,
            format!(
                "6969692d646f6f722f7631006a61696c007838365f36340000000001{}",
                "ab".repeat(32)
            )
        );
    }

    #[test]
    fn the_epoch_is_big_endian() {
        for epoch in [0u32, 1, 255, 256, 65_535, 65_536, 16_777_216, u32::MAX] {
            let message = signed_message(Role::Vmm, Arch::X86_64, epoch, &HASH);
            let bytes = message.as_bytes();
            let at = bytes.len() - 32 - 4;
            assert_eq!(bytes[at..at + 4], epoch.to_be_bytes());
            assert_eq!(bytes[at + 4..], HASH);
        }
    }

    /// No two inputs give the same message: every field is fixed-length or
    /// NUL-terminated, and role and arch names have no NUL.
    #[test]
    fn different_inputs_give_different_messages() {
        let mut seen = std::collections::HashSet::new();
        let mut count = 0;
        for role in crate::role::ROLES {
            for arch in [Arch::X86_64, Arch::Aarch64] {
                for epoch in [0, 1, 2, 256, u32::MAX] {
                    for hash in [[0u8; 32], [1; 32], HASH] {
                        let message = signed_message(role, arch, epoch, &hash);
                        assert!(message.as_bytes().starts_with(MESSAGE_PREFIX));
                        seen.insert(message.as_bytes().to_vec());
                        count += 1;
                    }
                }
            }
        }
        assert_eq!(seen.len(), count);
        for role in crate::role::ROLES {
            assert!(!role.name().contains('\0'));
        }
        for arch in [Arch::X86_64, Arch::Aarch64] {
            assert!(!arch.name().contains('\0'));
        }
    }
}
