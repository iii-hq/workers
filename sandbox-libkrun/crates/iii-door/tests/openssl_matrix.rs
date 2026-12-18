//! The stock-openssl signer (`tests/vectors/sign-openssl.sh`, the commands
//! the CI sign job runs inline) and the door's verifier agree on every role,
//! arch and epoch byte pattern, with a fresh key. Skipped without an
//! OpenSSL 3 `openssl` on PATH.

use iii_door::{
    Arch, DoorError, KeyId, Role,
    message::signed_message,
    sigfile::SignatureFile,
    trust::{TrustFile, key_line},
    verify::{Admission, admit},
};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn openssl_3() -> bool {
    Command::new("openssl")
        .arg("version")
        .output()
        .is_ok_and(|o| o.status.success() && o.stdout.starts_with(b"OpenSSL 3"))
}

fn openssl(dir: &Path, args: &[&str]) -> Vec<u8> {
    let out = Command::new("openssl")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "openssl {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn sign_script(dir: &Path, role: &str, arch: &str, epoch: &str) -> std::process::Output {
    Command::new("bash")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/vectors/sign-openssl.sh"))
        .args(["key.pem", "payload", role, arch, epoch])
        .current_dir(dir)
        .output()
        .unwrap()
}

fn last_32(der: &[u8]) -> [u8; 32] {
    der[der.len() - 32..].try_into().unwrap()
}

#[test]
fn openssl_signatures_verify_for_every_role_arch_and_epoch() {
    if !openssl_3() {
        // CI on Linux must prove that openssl and the verifier agree.
        assert!(
            std::env::var_os("CI").is_none() || !cfg!(target_os = "linux"),
            "CI needs an OpenSSL 3 openssl on PATH"
        );
        eprintln!("skipped: no OpenSSL 3 openssl on PATH");
        return;
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = TempDir(
        std::env::temp_dir().join(format!("iii-door-openssl-{}-{nanos}", std::process::id())),
    );
    std::fs::create_dir(&dir.0).unwrap();
    let dir = &dir.0;

    openssl(
        dir,
        &["genpkey", "-algorithm", "ed25519", "-out", "key.pem"],
    );
    let public = last_32(&openssl(
        dir,
        &["pkey", "-in", "key.pem", "-pubout", "-outform", "DER"],
    ));
    let seed = last_32(&openssl(
        dir,
        &["pkey", "-in", "key.pem", "-outform", "DER"],
    ));
    let signer = ed25519_dalek::SigningKey::from_bytes(&seed);
    assert_eq!(signer.verifying_key().to_bytes(), public);

    let payload: Vec<u8> = (0..4099u32).map(|i| (i * 7 + 3) as u8).collect();
    std::fs::write(dir.join("payload"), &payload).unwrap();
    let sha256: [u8; 32] = Sha256::digest(&payload).into();
    let trust = TrustFile::parse(format!("{}\n", key_line(&public)).as_bytes(), &[]).unwrap();

    for role in [Role::Vmm, Role::Jail] {
        for arch in [Arch::X86_64, Arch::Aarch64] {
            for epoch in [
                0u32,
                1,
                127,
                128,
                255,
                256,
                0x0080_0000,
                0x0100_0000,
                0x7fff_ffff,
                0x8000_0000,
                u32::MAX,
            ] {
                let out = sign_script(dir, role.name(), arch.name(), &epoch.to_string());
                assert!(
                    out.status.success(),
                    "{}",
                    String::from_utf8_lossy(&out.stderr)
                );
                let file = SignatureFile::parse(&out.stdout).unwrap();
                assert_eq!(file.to_text().as_bytes(), &out.stdout[..]);
                assert_eq!(
                    (file.role, file.arch, file.epoch, file.key),
                    (role, arch, epoch, KeyId::of(&public))
                );
                // ed25519-dalek makes the same bytes (pure Ed25519 is deterministic).
                let message = signed_message(role, arch, epoch, &sha256);
                let ours = ed25519_dalek::Signer::sign(&signer, message.as_bytes()).to_bytes();
                assert_eq!(ours, file.sig, "{role:?} {arch:?} {epoch}");

                let got = admit(role, arch, &sha256, Some(&file), &trust, &[], 1);
                if !role.signed_arches().contains(&arch) {
                    assert_eq!(got, Err(DoorError::UnsupportedArch));
                    continue;
                }
                if epoch >= 1 {
                    assert_eq!(
                        got,
                        Ok(Admission::Signed {
                            key: file.key,
                            epoch
                        })
                    );
                } else {
                    assert_eq!(got, Err(DoorError::Epoch));
                }
                assert!(admit(role, arch, &sha256, Some(&file), &trust, &[], 0).is_ok());
            }
        }
    }

    // The script refuses what the door would refuse.
    for (role, arch, epoch) in [
        ("vm", "x86_64", "1"),
        ("JAIL", "x86_64", "1"),
        ("jail", "amd64", "1"),
        ("jail", "x86_64", "01"),
        ("jail", "x86_64", "-1"),
        ("jail", "x86_64", "4294967296"),
        ("jail", "x86_64", ""),
    ] {
        let out = sign_script(dir, role, arch, epoch);
        assert_eq!(out.status.code(), Some(2), "{role} {arch} {epoch:?}");
        assert!(out.stdout.is_empty());
    }
}
