//! Ed25519 signing for the adapter's dev self-sign (feature `dev-sign`; the
//! door binary is built without it). Gives the same bytes as `openssl
//! pkeyutl -sign -rawin` (pure Ed25519 is deterministic).

use crate::{arch::Arch, keys::KeyId, message::signed_message, role::Role, sigfile::SignatureFile};
use ed25519_dalek::Signer as _;

/// The public key of a 32-byte seed.
pub fn public_key(seed: &[u8; 32]) -> [u8; 32] {
    ed25519_dalek::SigningKey::from_bytes(seed)
        .verifying_key()
        .to_bytes()
}

/// The signature file for a payload hash, signed with `seed`.
pub fn sign_payload(
    seed: &[u8; 32],
    role: Role,
    arch: Arch,
    epoch: u32,
    payload_sha256: &[u8; 32],
) -> SignatureFile {
    let key = ed25519_dalek::SigningKey::from_bytes(seed);
    let message = signed_message(role, arch, epoch, payload_sha256);
    SignatureFile {
        role,
        arch,
        epoch,
        key: KeyId::of(&key.verifying_key().to_bytes()),
        sig: key.sign(message.as_bytes()).to_bytes(),
    }
}
