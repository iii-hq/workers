//! The shared test vectors of `tests/vectors/` (made with stock openssl, see
//! DESIGN-NOTES.md): the openssl signer of the CI sign job and the door's
//! verifier agree byte for byte. The key there is a TEST-ONLY key.

use iii_door::{
    Arch, KeyId, RELEASE_KEYS, Role, devkey,
    message::signed_message,
    sigfile::SignatureFile,
    trust::TrustFile,
    verify::{Admission, admit, verify_strict},
};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

fn vector(name: &str) -> Vec<u8> {
    std::fs::read(dir().join(name)).unwrap()
}

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/vectors")
}

fn payload_sha256() -> [u8; 32] {
    Sha256::digest(vector("payload")).into()
}

fn public() -> [u8; 32] {
    devkey::parse_key_file(&vector("test-only-key.pub")).unwrap()
}

#[test]
fn the_message_is_the_openssl_message() {
    let message = signed_message(Role::Jail, Arch::X86_64, 1, &payload_sha256());
    let hex = String::from_utf8(vector("payload.message.hex")).unwrap();
    assert_eq!(
        format!("{}\n", iii_door::hex::encode_lower(message.as_bytes())),
        hex
    );
}

#[test]
fn the_openssl_signature_verifies() {
    let file = vector("payload.iii-sig");
    let sig = SignatureFile::parse(&file).unwrap();
    assert_eq!(sig.to_text().as_bytes(), &file[..]);
    assert_eq!(
        (sig.role, sig.arch, sig.epoch),
        (Role::Jail, Arch::X86_64, 1)
    );
    assert_eq!(sig.key, KeyId::of(&public()));
    let message = signed_message(sig.role, sig.arch, sig.epoch, &payload_sha256());
    verify_strict(&public(), message.as_bytes(), &sig.sig).unwrap();

    // One flipped bit anywhere fails.
    let mut other = sig.sig;
    other[10] ^= 1;
    assert!(verify_strict(&public(), message.as_bytes(), &other).is_err());
    let vmm = signed_message(Role::Vmm, sig.arch, sig.epoch, &payload_sha256());
    assert!(verify_strict(&public(), vmm.as_bytes(), &sig.sig).is_err());
}

#[test]
fn ed25519_dalek_signs_the_same_bytes_as_openssl() {
    let seed = devkey::parse_key_file(&vector("test-only-key")).unwrap();
    let key = ed25519_dalek::SigningKey::from_bytes(&seed);
    assert_eq!(key.verifying_key().to_bytes(), public());
    let message = signed_message(Role::Jail, Arch::X86_64, 1, &payload_sha256());
    let ours = ed25519_dalek::Signer::sign(&key, message.as_bytes()).to_bytes();
    assert_eq!(
        ours,
        SignatureFile::parse(&vector("payload.iii-sig"))
            .unwrap()
            .sig
    );
}

/// The vector trust file without its `key` line (its pins only).
fn vector_trust_pins_only() -> String {
    String::from_utf8(vector("iii-door.trust"))
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with("key "))
        .map(|l| format!("{l}\n"))
        .collect()
}

#[test]
fn the_door_never_trusts_the_test_only_key() {
    assert_eq!(KeyId::of(&public()), iii_door::keys::TEST_ONLY_KEY_ID);
    assert_eq!(
        TrustFile::parse(&vector("iii-door.trust"), RELEASE_KEYS),
        Err(iii_door::DoorError::TrustFile)
    );
    let key_line = format!("{}\n", iii_door::trust::key_line(&public()));
    assert_eq!(
        TrustFile::parse(key_line.as_bytes(), RELEASE_KEYS),
        Err(iii_door::DoorError::TrustFile)
    );
    assert!(TrustFile::parse(vector_trust_pins_only().as_bytes(), RELEASE_KEYS).is_ok());
}

#[test]
fn the_trust_file_admits_by_key_and_by_pin() {
    // The test-only key is added by hand: no trust file can name it.
    let mut trust = TrustFile::parse(vector_trust_pins_only().as_bytes(), RELEASE_KEYS).unwrap();
    assert!(trust.keys.is_empty());
    trust.keys.push(iii_door::TrustedKey {
        id: KeyId::of(&public()),
        public: public(),
    });
    let sig = SignatureFile::parse(&vector("payload.iii-sig")).unwrap();
    let hash = payload_sha256();
    let only_keys = TrustFile {
        pins: vec![],
        ..trust.clone()
    };
    assert_eq!(
        admit(
            Role::Jail,
            Arch::X86_64,
            &hash,
            Some(&sig),
            &only_keys,
            RELEASE_KEYS,
            1
        ),
        Ok(Admission::Signed {
            key: sig.key,
            epoch: 1
        })
    );
    assert_eq!(
        admit(
            Role::Jail,
            Arch::X86_64,
            &hash,
            None,
            &trust,
            RELEASE_KEYS,
            1
        ),
        Ok(Admission::Pinned)
    );
    use iii_door::DoorError as E;
    let refused = |role, arch, sig, trust: &TrustFile, epoch_min| {
        admit(role, arch, &hash, sig, trust, RELEASE_KEYS, epoch_min).unwrap_err()
    };
    assert_eq!(
        refused(Role::Jail, Arch::X86_64, Some(&sig), &only_keys, 2),
        E::Epoch
    );
    assert_eq!(
        refused(Role::Jail, Arch::Aarch64, Some(&sig), &only_keys, 1),
        E::SignatureArch
    );
    assert_eq!(
        refused(Role::Vmm, Arch::X86_64, Some(&sig), &only_keys, 1),
        E::SignatureRole
    );
    assert_eq!(
        refused(
            Role::Jail,
            Arch::X86_64,
            Some(&sig),
            &TrustFile::default(),
            1
        ),
        E::UnknownKey
    );
    assert_eq!(
        refused(Role::Jail, Arch::X86_64, None, &only_keys, 1),
        E::NoSignature
    );
    let other_pin = TrustFile {
        pins: vec![iii_door::trust::Pin {
            role: Role::Jail,
            sha256: [0; 32],
        }],
        ..only_keys.clone()
    };
    assert_eq!(
        refused(Role::Jail, Arch::X86_64, None, &other_pin, 1),
        E::PinMismatch
    );
}

#[test]
fn the_trust_file_is_strict() {
    // The vector with another (fresh, not test-only) key in its key line.
    let other = ed25519_dalek::SigningKey::from_bytes(&[0x11; 32])
        .verifying_key()
        .to_bytes();
    let other_line = iii_door::trust::key_line(&other);
    let good = format!("{other_line}\n{}", vector_trust_pins_only());
    assert!(TrustFile::parse(good.as_bytes(), RELEASE_KEYS).is_ok());
    let key_line = other_line.as_str();
    let pin_line = good.lines().find(|l| l.starts_with("pin ")).unwrap();
    let wrong_id = key_line.replacen(KeyId::of(&other).as_str(), KeyId::of(&public()).as_str(), 1);
    for text in [
        format!("{good}frobnicate\n"),
        format!("{good}{key_line}\n"),
        format!("{good}{pin_line}\n"),
        good.replace("pin jail", "pin JAIL"),
        good.replace(key_line, &wrong_id),
        good.replace(key_line, &format!(" {key_line}")),
        good.replace(key_line, &format!("{key_line} ")),
        good.replace('\n', "\r\n"),
        good.trim_end().to_string(),
    ] {
        assert_eq!(
            TrustFile::parse(text.as_bytes(), RELEASE_KEYS),
            Err(iii_door::DoorError::TrustFile),
            "{text:?}"
        );
    }
    // An id that a compiled key has is refused.
    let release = [iii_door::TrustedKey {
        id: KeyId::of(&other),
        public: other,
    }];
    assert!(TrustFile::parse(good.as_bytes(), &release).is_err());
    assert_eq!(
        TrustFile::parse(b"", RELEASE_KEYS),
        Ok(TrustFile::default())
    );
}

/// Runs the inline openssl commands of the CI sign job (`sign-openssl.sh`)
/// when an OpenSSL 3 `openssl` is on PATH: they still make the vector file.
#[test]
fn the_openssl_commands_still_make_the_vector() {
    let version = std::process::Command::new("openssl")
        .arg("version")
        .output();
    if !version.is_ok_and(|o| o.status.success() && o.stdout.starts_with(b"OpenSSL 3")) {
        // CI on Linux must prove that the openssl commands still work.
        assert!(
            std::env::var_os("CI").is_none() || !cfg!(target_os = "linux"),
            "CI needs an OpenSSL 3 openssl on PATH"
        );
        eprintln!("skipped: no OpenSSL 3 openssl on PATH");
        return;
    }
    let out = std::process::Command::new("bash")
        .arg(dir().join("sign-openssl.sh"))
        .args(["test-only-key.pem", "payload", "jail", "x86_64", "1"])
        .current_dir(dir())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout, vector("payload.iii-sig"));
}
