//! The decision over a hashed payload (design sections 4.3, 12). Pure: the
//! same function for `check` and for an exec.

use crate::{
    arch::Arch,
    error::DoorError,
    keys::{KeyId, TrustedKey},
    message::signed_message,
    role::Role,
    sigfile::SignatureFile,
    trust::TrustFile,
};

/// What admitted the payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    /// A valid signature by this key, at this epoch.
    Signed { key: KeyId, epoch: u32 },
    /// A `pin <role> <sha256>` line of the trust file.
    Pinned,
}

/// Admit or refuse a payload, in this order (the first failure wins):
///
/// 1. a pin of `role` equal to `sha256` → [`Admission::Pinned`] (the
///    signature, if any, is not read further);
/// 2. no signature (`sig-fd` was `-`) → [`DoorError::PinMismatch`] when the
///    role has pins, else [`DoorError::NoSignature`];
/// 3. `sig.role != role` → [`DoorError::SignatureRole`];
/// 4. `sig.arch != arch` → [`DoorError::SignatureArch`];
/// 5. `sig.epoch < epoch_min` → [`DoorError::Epoch`];
/// 6. `sig.key` in `release` (compiled), else in `trust` → else
///    [`DoorError::UnknownKey`];
/// 7. Ed25519 strict verify of `signed_message(role, arch, sig.epoch, sha256)`
///    → else [`DoorError::BadSignature`].
///
/// `arch` is the door's own arch (the payload's ELF arch was already checked
/// against it).
pub fn admit(
    role: Role,
    arch: Arch,
    sha256: &[u8; 32],
    sig: Option<&SignatureFile>,
    trust: &TrustFile,
    release: &[TrustedKey],
    epoch_min: u32,
) -> Result<Admission, DoorError> {
    if trust.pinned(role, sha256) {
        return Ok(Admission::Pinned);
    }
    let Some(sig) = sig else {
        return Err(if trust.has_pins(role) {
            DoorError::PinMismatch
        } else {
            DoorError::NoSignature
        });
    };
    if sig.role != role {
        return Err(DoorError::SignatureRole);
    }
    if sig.arch != arch {
        return Err(DoorError::SignatureArch);
    }
    if sig.epoch < epoch_min {
        return Err(DoorError::Epoch);
    }
    let key = release
        .iter()
        .find(|k| k.id == sig.key)
        .or_else(|| trust.key(&sig.key))
        .ok_or(DoorError::UnknownKey)?;
    let message = signed_message(role, arch, sig.epoch, sha256);
    verify_strict(&key.public, message.as_bytes(), &sig.sig)?;
    Ok(Admission::Signed {
        key: sig.key,
        epoch: sig.epoch,
    })
}

/// Ed25519 strict verification (`ed25519-dalek` `verify_strict`: rejects
/// small-order keys and non-canonical `R`/`S`). A public key that is not a
/// valid point is [`DoorError::BadSignature`] too.
pub fn verify_strict(public: &[u8; 32], message: &[u8], sig: &[u8; 64]) -> Result<(), DoorError> {
    let key =
        ed25519_dalek::VerifyingKey::from_bytes(public).map_err(|_| DoorError::BadSignature)?;
    key.verify_strict(message, &ed25519_dalek::Signature::from_bytes(sig))
        .map_err(|_| DoorError::BadSignature)
}
