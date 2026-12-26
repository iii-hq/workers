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
/// 0. `arch` not in `role.signed_arches()` (role `vmm` on aarch64) →
///    [`DoorError::UnsupportedArch`], pinned or not;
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
/// `arch` must be the door's own arch (the payload's ELF arch was already
/// checked against it), never a value from the signature file: the door
/// calls [`admit_native`], which takes it from [`Arch::native`].
pub fn admit(
    role: Role,
    arch: Arch,
    sha256: &[u8; 32],
    sig: Option<&SignatureFile>,
    trust: &TrustFile,
    release: &[TrustedKey],
    epoch_min: u32,
) -> Result<Admission, DoorError> {
    if !role.signed_arches().contains(&arch) {
        return Err(DoorError::UnsupportedArch);
    }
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

/// [`admit`] for the door: the arch is [`Arch::native`] (`None` →
/// [`DoorError::UnsupportedArch`]), and `sig` is the signature file's raw
/// bytes (`None` for `-`), parsed only when no pin admits the payload, so a
/// stale signature file beside a pinned build does not refuse it. An
/// unparsable file is [`DoorError::SignatureFormat`].
pub fn admit_native(
    role: Role,
    sha256: &[u8; 32],
    sig: Option<&[u8]>,
    trust: &TrustFile,
    release: &[TrustedKey],
    epoch_min: u32,
) -> Result<Admission, DoorError> {
    let arch = Arch::native().ok_or(DoorError::UnsupportedArch)?;
    if !role.signed_arches().contains(&arch) {
        return Err(DoorError::UnsupportedArch);
    }
    if trust.pinned(role, sha256) {
        return Ok(Admission::Pinned);
    }
    let sig = sig.map(SignatureFile::parse).transpose()?;
    admit(role, arch, sha256, sig.as_ref(), trust, release, epoch_min)
}

/// Whether `public` is an Ed25519 public key the door can trust: the
/// canonical encoding of a curve point that has no small-order (torsion)
/// part. Every honestly made key (`a·B`) passes. The trust file refuses any
/// other key, so its key id always names the bytes the signer used.
pub fn valid_public_key(public: &[u8; 32]) -> bool {
    let Ok(key) = ed25519_dalek::VerifyingKey::from_bytes(public) else {
        return false;
    };
    let point = key.to_edwards();
    !key.is_weak() && point.is_torsion_free() && point.compress().to_bytes() == *public
}

/// Ed25519 strict verification (`ed25519-dalek` `verify_strict`: rejects
/// small-order keys and non-canonical `R`/`S`). A public key that fails
/// [`valid_public_key`] is [`DoorError::BadSignature`] too: a compiled
/// release key gets the same check as a trust file key.
pub fn verify_strict(public: &[u8; 32], message: &[u8], sig: &[u8; 64]) -> Result<(), DoorError> {
    if !valid_public_key(public) {
        return Err(DoorError::BadSignature);
    }
    let key =
        ed25519_dalek::VerifyingKey::from_bytes(public).map_err(|_| DoorError::BadSignature)?;
    key.verify_strict(message, &ed25519_dalek::Signature::from_bytes(sig))
        .map_err(|_| DoorError::BadSignature)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trust::Pin;
    use ed25519_dalek::Signer as _;

    const SEED: [u8; 32] = [0x42; 32];
    const OTHER_SEED: [u8; 32] = [0x43; 32];
    const HASH: [u8; 32] = [0xa5; 32];

    fn public_of(seed: &[u8; 32]) -> [u8; 32] {
        ed25519_dalek::SigningKey::from_bytes(seed)
            .verifying_key()
            .to_bytes()
    }

    fn trusted(seed: &[u8; 32]) -> TrustedKey {
        let public = public_of(seed);
        TrustedKey {
            id: KeyId::of(&public),
            public,
        }
    }

    /// A signature file over the honest message of these fields.
    fn signed(
        seed: &[u8; 32],
        role: Role,
        arch: Arch,
        epoch: u32,
        sha256: &[u8; 32],
    ) -> SignatureFile {
        let key = ed25519_dalek::SigningKey::from_bytes(seed);
        let message = signed_message(role, arch, epoch, sha256);
        SignatureFile {
            role,
            arch,
            epoch,
            key: KeyId::of(&key.verifying_key().to_bytes()),
            sig: key.sign(message.as_bytes()).to_bytes(),
        }
    }

    fn trust_with(keys: &[TrustedKey], pins: &[Pin]) -> TrustFile {
        TrustFile {
            keys: keys.to_vec(),
            pins: pins.to_vec(),
        }
    }

    fn admit_jail(
        sig: Option<&SignatureFile>,
        trust: &TrustFile,
        release: &[TrustedKey],
        epoch_min: u32,
    ) -> Result<Admission, DoorError> {
        admit(
            Role::Jail,
            Arch::X86_64,
            &HASH,
            sig,
            trust,
            release,
            epoch_min,
        )
    }

    #[test]
    fn a_trust_file_key_or_a_release_key_admits_a_good_signature() {
        let sig = signed(&SEED, Role::Jail, Arch::X86_64, 1, &HASH);
        let ok = Ok(Admission::Signed {
            key: sig.key,
            epoch: 1,
        });
        assert_eq!(
            admit_jail(Some(&sig), &trust_with(&[trusted(&SEED)], &[]), &[], 1),
            ok
        );
        assert_eq!(
            admit_jail(Some(&sig), &TrustFile::default(), &[trusted(&SEED)], 1),
            ok
        );
        // Every role and arch, each with its own message; role vmm exists
        // only on x86_64, pinned or signed.
        for role in crate::role::ROLES {
            for arch in [Arch::X86_64, Arch::Aarch64] {
                let sig = signed(&SEED, role, arch, 7, &HASH);
                let pin = Pin { role, sha256: HASH };
                let got = admit(
                    role,
                    arch,
                    &HASH,
                    Some(&sig),
                    &TrustFile::default(),
                    &[trusted(&SEED)],
                    7,
                );
                let pinned = admit(role, arch, &HASH, None, &trust_with(&[], &[pin]), &[], 7);
                if role.signed_arches().contains(&arch) {
                    assert_eq!(
                        got,
                        Ok(Admission::Signed {
                            key: sig.key,
                            epoch: 7
                        })
                    );
                    assert_eq!(pinned, Ok(Admission::Pinned));
                } else {
                    assert_eq!((role, arch), (Role::Vmm, Arch::Aarch64));
                    assert_eq!(got, Err(DoorError::UnsupportedArch));
                    assert_eq!(pinned, Err(DoorError::UnsupportedArch));
                }
            }
        }
    }

    #[test]
    fn admit_native_takes_the_door_arch_and_checks_the_pin_first() {
        let Some(arch) = Arch::native() else { return };
        let trust = trust_with(&[trusted(&SEED)], &[]);
        let good = signed(&SEED, Role::Jail, arch, 2, &HASH).to_text();
        assert_eq!(
            admit_native(Role::Jail, &HASH, Some(good.as_bytes()), &trust, &[], 1),
            Ok(Admission::Signed {
                key: trusted(&SEED).id,
                epoch: 2
            })
        );
        // A signature for the other arch is refused for its arch.
        let other = match arch {
            Arch::X86_64 => Arch::Aarch64,
            Arch::Aarch64 => Arch::X86_64,
        };
        let foreign = signed(&SEED, Role::Jail, other, 2, &HASH).to_text();
        assert_eq!(
            admit_native(Role::Jail, &HASH, Some(foreign.as_bytes()), &trust, &[], 1),
            Err(DoorError::SignatureArch)
        );
        // Garbage or nothing: format error, or the pin decides.
        assert_eq!(
            admit_native(Role::Jail, &HASH, Some(b"junk"), &trust, &[], 1),
            Err(DoorError::SignatureFormat)
        );
        assert_eq!(
            admit_native(Role::Jail, &HASH, None, &trust, &[], 1),
            Err(DoorError::NoSignature)
        );
        let pinned = trust_with(
            &[],
            &[Pin {
                role: Role::Jail,
                sha256: HASH,
            }],
        );
        assert_eq!(
            admit_native(Role::Jail, &HASH, Some(b"junk"), &pinned, &[], 1),
            Ok(Admission::Pinned)
        );
        let vmm_pin = trust_with(
            &[],
            &[Pin {
                role: Role::Vmm,
                sha256: HASH,
            }],
        );
        let vmm = admit_native(Role::Vmm, &HASH, None, &vmm_pin, &[], 1);
        if arch == Arch::X86_64 {
            assert_eq!(vmm, Ok(Admission::Pinned));
        } else {
            assert_eq!(vmm, Err(DoorError::UnsupportedArch));
        }
    }

    /// A compiled key that is not a strict point is refused at verify time:
    /// `build.rs` does not check points.
    #[test]
    fn a_mixed_order_release_key_is_refused() {
        let a = ed25519_dalek::VerifyingKey::from_bytes(&public_of(&SEED))
            .unwrap()
            .to_edwards();
        let t = ed25519_dalek::VerifyingKey::from_bytes(&hex32(
            "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
        ))
        .unwrap()
        .to_edwards();
        let mixed = (a + t).compress().to_bytes();
        let key = TrustedKey {
            id: KeyId::of(&mixed),
            public: mixed,
        };
        let mut sig = signed(&SEED, Role::Jail, Arch::X86_64, 1, &HASH);
        sig.key = key.id;
        assert_eq!(
            admit_jail(Some(&sig), &TrustFile::default(), &[key], 1),
            Err(DoorError::BadSignature)
        );
        let message = signed_message(Role::Jail, Arch::X86_64, 1, &HASH);
        assert_eq!(
            verify_strict(&mixed, message.as_bytes(), &sig.sig),
            Err(DoorError::BadSignature)
        );
    }

    #[test]
    fn the_epoch_must_reach_epoch_min() {
        let trust = trust_with(&[trusted(&SEED)], &[]);
        for (epoch, epoch_min, ok) in [
            (1, 1, true),
            (2, 1, true),
            (1, 2, false),
            (0, 1, false),
            (u32::MAX, u32::MAX, true),
            (u32::MAX - 1, u32::MAX, false),
            (u32::MAX, 1, true),
        ] {
            let sig = signed(&SEED, Role::Jail, Arch::X86_64, epoch, &HASH);
            let got = admit_jail(Some(&sig), &trust, &[], epoch_min);
            if ok {
                assert_eq!(
                    got,
                    Ok(Admission::Signed {
                        key: sig.key,
                        epoch
                    })
                );
            } else {
                assert_eq!(got, Err(DoorError::Epoch), "{epoch} < {epoch_min}");
            }
        }
    }

    #[test]
    fn each_mismatch_has_its_own_error() {
        let trust = trust_with(&[trusted(&SEED)], &[]);
        let good = signed(&SEED, Role::Jail, Arch::X86_64, 3, &HASH);
        let refused = |sig: &SignatureFile, trust: &TrustFile| {
            admit_jail(Some(sig), trust, &[], 2).unwrap_err()
        };

        // Honest signatures for another role, arch, epoch, key or payload.
        assert_eq!(
            refused(&signed(&SEED, Role::Vmm, Arch::X86_64, 3, &HASH), &trust),
            DoorError::SignatureRole
        );
        assert_eq!(
            refused(&signed(&SEED, Role::Jail, Arch::Aarch64, 3, &HASH), &trust),
            DoorError::SignatureArch
        );
        assert_eq!(
            refused(&signed(&SEED, Role::Jail, Arch::X86_64, 1, &HASH), &trust),
            DoorError::Epoch
        );
        assert_eq!(
            refused(
                &signed(&OTHER_SEED, Role::Jail, Arch::X86_64, 3, &HASH),
                &trust
            ),
            DoorError::UnknownKey
        );
        assert_eq!(
            refused(
                &signed(&SEED, Role::Jail, Arch::X86_64, 3, &[0; 32]),
                &trust
            ),
            DoorError::BadSignature
        );
        assert_eq!(refused(&good, &TrustFile::default()), DoorError::UnknownKey);

        // A file whose fields were edited after signing: the message binds them.
        let edit = |f: &dyn Fn(&mut SignatureFile)| {
            let mut sig = good.clone();
            f(&mut sig);
            sig
        };
        assert_eq!(
            refused(&edit(&|s| s.epoch = 4), &trust),
            DoorError::BadSignature
        );
        let as_jail = signed(&SEED, Role::Vmm, Arch::X86_64, 3, &HASH);
        let as_jail = SignatureFile {
            role: Role::Jail,
            ..as_jail
        };
        assert_eq!(refused(&as_jail, &trust), DoorError::BadSignature);
        let as_x86 = signed(&SEED, Role::Jail, Arch::Aarch64, 3, &HASH);
        let as_x86 = SignatureFile {
            arch: Arch::X86_64,
            ..as_x86
        };
        assert_eq!(refused(&as_x86, &trust), DoorError::BadSignature);
        // Another trusted key's id on this key's signature.
        let both = trust_with(&[trusted(&SEED), trusted(&OTHER_SEED)], &[]);
        assert_eq!(
            refused(&edit(&|s| s.key = trusted(&OTHER_SEED).id), &both),
            DoorError::BadSignature
        );
        // A trust entry whose id names another public key.
        let lying = trust_with(
            &[TrustedKey {
                id: good.key,
                public: public_of(&OTHER_SEED),
            }],
            &[],
        );
        assert_eq!(refused(&good, &lying), DoorError::BadSignature);
    }

    #[test]
    fn the_first_failure_in_the_documented_order_wins() {
        let trust = trust_with(&[trusted(&SEED)], &[]);
        // Wrong role, arch, epoch and key at once: role.
        let all = signed(&OTHER_SEED, Role::Vmm, Arch::Aarch64, 0, &[0; 32]);
        assert_eq!(
            admit_jail(Some(&all), &trust, &[], 1),
            Err(DoorError::SignatureRole)
        );
        // Wrong arch, epoch and key: arch.
        let sig = SignatureFile {
            role: Role::Jail,
            ..all.clone()
        };
        assert_eq!(
            admit_jail(Some(&sig), &trust, &[], 1),
            Err(DoorError::SignatureArch)
        );
        // Wrong epoch and key: epoch.
        let sig = SignatureFile {
            arch: Arch::X86_64,
            ..sig
        };
        assert_eq!(
            admit_jail(Some(&sig), &trust, &[], 1),
            Err(DoorError::Epoch)
        );
        // Wrong key and bad signature: key.
        let sig = SignatureFile { epoch: 1, ..sig };
        assert_eq!(
            admit_jail(Some(&sig), &trust, &[], 1),
            Err(DoorError::UnknownKey)
        );
    }

    #[test]
    fn a_pin_admits_without_a_signature_and_only_for_its_role() {
        let jail_pin = Pin {
            role: Role::Jail,
            sha256: HASH,
        };
        let vmm_pin = Pin {
            role: Role::Vmm,
            sha256: HASH,
        };
        let other_pin = Pin {
            role: Role::Jail,
            sha256: [0; 32],
        };

        assert_eq!(
            admit_jail(None, &trust_with(&[], &[jail_pin]), &[], 1),
            Ok(Admission::Pinned)
        );
        assert_eq!(
            admit_jail(None, &trust_with(&[], &[other_pin, jail_pin]), &[], 1),
            Ok(Admission::Pinned)
        );
        // The pin wins even over a signature that would be refused.
        let bad = signed(&OTHER_SEED, Role::Vmm, Arch::Aarch64, 0, &[0; 32]);
        assert_eq!(
            admit_jail(Some(&bad), &trust_with(&[], &[jail_pin]), &[], 1),
            Ok(Admission::Pinned)
        );
        // Pins have no epoch.
        assert_eq!(
            admit_jail(None, &trust_with(&[], &[jail_pin]), &[], u32::MAX),
            Ok(Admission::Pinned)
        );

        // A pin of the other role is no pin for this one.
        assert_eq!(
            admit_jail(None, &trust_with(&[], &[vmm_pin]), &[], 1),
            Err(DoorError::NoSignature)
        );
        assert_eq!(
            admit_jail(None, &TrustFile::default(), &[], 1),
            Err(DoorError::NoSignature)
        );
        assert_eq!(
            admit_jail(None, &trust_with(&[], &[other_pin]), &[], 1),
            Err(DoorError::PinMismatch)
        );
        // Pins of the role that do not match: the signature decides.
        let good = signed(&SEED, Role::Jail, Arch::X86_64, 1, &HASH);
        assert_eq!(
            admit_jail(
                Some(&good),
                &trust_with(&[trusted(&SEED)], &[other_pin]),
                &[],
                1
            ),
            Ok(Admission::Signed {
                key: good.key,
                epoch: 1
            })
        );
        assert_eq!(
            admit_jail(
                Some(&bad),
                &trust_with(&[trusted(&SEED)], &[other_pin]),
                &[],
                1
            ),
            Err(DoorError::SignatureRole)
        );
    }

    #[test]
    fn every_flipped_bit_of_signature_hash_or_key_is_refused() {
        let trust = trust_with(&[trusted(&SEED)], &[]);
        let good = signed(&SEED, Role::Jail, Arch::X86_64, 1, &HASH);
        // Every third bit (debug builds verify slowly), all bytes covered.
        for bit in (0..512).step_by(3) {
            let mut sig = good.clone();
            sig.sig[bit / 8] ^= 1 << (bit % 8);
            assert_eq!(
                admit_jail(Some(&sig), &trust, &[], 1),
                Err(DoorError::BadSignature),
                "sig bit {bit}"
            );
        }
        for bit in (0..256).step_by(3) {
            let mut hash = HASH;
            hash[bit / 8] ^= 1 << (bit % 8);
            assert_eq!(
                admit(Role::Jail, Arch::X86_64, &hash, Some(&good), &trust, &[], 1),
                Err(DoorError::BadSignature),
                "hash bit {bit}"
            );
        }
        for bit in (0..256).step_by(3) {
            let mut public = public_of(&SEED);
            public[bit / 8] ^= 1 << (bit % 8);
            let key = TrustedKey {
                id: good.key,
                public,
            };
            assert_eq!(
                admit_jail(Some(&good), &trust_with(&[key], &[]), &[], 1),
                Err(DoorError::BadSignature),
                "key bit {bit}"
            );
        }
    }

    /// `S + ℓ` (a malleated signature) verifies under a check of the top 3
    /// bits only; strict verification refuses it.
    #[test]
    fn a_non_canonical_s_is_refused() {
        const L: [u8; 32] = [
            0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9,
            0xde, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x10,
        ];
        let trust = trust_with(&[trusted(&SEED)], &[]);
        let mut sig = signed(&SEED, Role::Jail, Arch::X86_64, 1, &HASH);
        let mut carry = 0u16;
        for (i, l) in L.iter().enumerate() {
            let sum = u16::from(sig.sig[32 + i]) + u16::from(*l) + carry;
            sig.sig[32 + i] = sum as u8;
            carry = sum >> 8;
        }
        assert_eq!(carry, 0);
        assert_eq!(sig.sig[63] & 0xe0, 0, "S + l keeps the top 3 bits clear");
        assert_eq!(
            admit_jail(Some(&sig), &trust, &[], 1),
            Err(DoorError::BadSignature)
        );
    }

    /// The identity point as a key, with `R` = identity and `S` = 0, passes
    /// the plain (cofactorless, non-strict) equation for EVERY message.
    #[test]
    fn a_small_order_key_is_refused() {
        let mut identity = [0u8; 32];
        identity[0] = 1;
        let key = TrustedKey {
            id: KeyId::of(&identity),
            public: identity,
        };
        let mut forged = [0u8; 64];
        forged[0] = 1;
        let sig = SignatureFile {
            role: Role::Jail,
            arch: Arch::X86_64,
            epoch: 1,
            key: key.id,
            sig: forged,
        };
        assert_eq!(
            admit_jail(Some(&sig), &trust_with(&[key], &[]), &[], 1),
            Err(DoorError::BadSignature)
        );
        assert!(!valid_public_key(&identity));
    }

    #[test]
    fn only_canonical_torsion_free_points_are_valid_keys() {
        assert!(valid_public_key(&public_of(&SEED)));
        assert!(valid_public_key(&public_of(&OTHER_SEED)));
        // Small-order points (canonical encodings of the 8-torsion).
        let small_order: [[u8; 32]; 4] = [
            // identity
            hex32("0100000000000000000000000000000000000000000000000000000000000000"),
            // order 2: (0, -1)
            hex32("ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f"),
            // order 4: (sqrt(-1), 0), both signs
            hex32("0000000000000000000000000000000000000000000000000000000000000000"),
            hex32("0000000000000000000000000000000000000000000000000000000000000080"),
        ];
        for p in small_order {
            assert!(!valid_public_key(&p), "{p:02x?}");
        }
        // Not on the curve (y = 2 has no x).
        let mut off = [0u8; 32];
        off[0] = 2;
        assert!(!valid_public_key(&off));
        // A non-canonical encoding of the identity: y = p + 1.
        assert!(!valid_public_key(&hex32(
            "eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f"
        )));
        // A real key plus a torsion point: mixed order.
        let mixed = {
            let a = ed25519_dalek::VerifyingKey::from_bytes(&public_of(&SEED))
                .unwrap()
                .to_edwards();
            let t = ed25519_dalek::VerifyingKey::from_bytes(&small_order[1])
                .unwrap()
                .to_edwards();
            (a + t).compress().to_bytes()
        };
        assert!(ed25519_dalek::VerifyingKey::from_bytes(&mixed).is_ok());
        assert!(!valid_public_key(&mixed));
    }

    fn hex32(text: &str) -> [u8; 32] {
        crate::hex::decode_lower::<32>(text.as_bytes()).unwrap()
    }
}
