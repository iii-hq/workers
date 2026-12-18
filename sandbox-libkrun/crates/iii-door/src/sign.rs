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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{trust::TrustFile, verify::admit};

    const SEED: &[u8] = include_bytes!("../tests/vectors/test-only-key");
    const PUB: &[u8] = include_bytes!("../tests/vectors/test-only-key.pub");
    const SIG: &[u8] = include_bytes!("../tests/vectors/payload.iii-sig");
    const PAYLOAD: &[u8] = include_bytes!("../tests/vectors/payload");

    #[test]
    fn signs_the_vector_like_openssl() {
        use sha2::{Digest, Sha256};
        let seed = crate::devkey::parse_key_file(SEED).unwrap();
        assert_eq!(
            public_key(&seed),
            crate::devkey::parse_key_file(PUB).unwrap()
        );
        let hash: [u8; 32] = Sha256::digest(PAYLOAD).into();
        let file = sign_payload(&seed, Role::Jail, Arch::X86_64, 1, &hash);
        assert_eq!(file.to_text().as_bytes(), SIG);
    }

    #[test]
    fn the_door_admits_what_it_signs_for_every_role_and_arch() {
        let seed = [9u8; 32];
        let public = public_key(&seed);
        let trust = TrustFile::parse(
            format!("{}\n", crate::trust::key_line(&public)).as_bytes(),
            &[],
        )
        .unwrap();
        for role in crate::role::ROLES {
            for arch in [Arch::X86_64, Arch::Aarch64] {
                let file = sign_payload(&seed, role, arch, 5, &[3; 32]);
                let parsed = SignatureFile::parse(file.to_text().as_bytes()).unwrap();
                assert_eq!(parsed, file);
                let got = admit(role, arch, &[3; 32], Some(&parsed), &trust, &[], 5);
                assert_eq!(got.is_ok(), role.signed_arches().contains(&arch));
            }
        }
    }
}
