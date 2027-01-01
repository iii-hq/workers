use backup::keys;
use base64::{Engine, engine::general_purpose::STANDARD};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    process::{Command, Stdio},
};

#[test]
fn offline_recovery_checks_the_vault_and_never_overwrites_a_key() {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("vault.json");
    let dest = dir.path().join("keys");
    fs::create_dir(&dest).unwrap();
    let id = "12345678-1234-1234-1234-123456789012";
    let key = [42u8; 32];
    let mut mac = Hmac::<Sha256>::new_from_slice(&key).unwrap();
    mac.update(b"iii-secrets/key-check/v1");
    let check = format!("{:x}", mac.finalize().into_bytes());
    let header = serde_json::json!({"vault_id":id,"key_check":&check[..16]});
    fs::write(&vault, header.to_string()).unwrap();
    let recover = |data: &[u8]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_backup"))
            .env_clear()
            .arg("--recover-key")
            .arg(&vault)
            .arg(&dest)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let envelope = keys::wrap("fixture", id, data).unwrap();
        let _ = writeln!(child.stdin.take().unwrap(), "fixture\n{envelope}");
        let output = child.wait_with_output().unwrap();
        assert!(output.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&output.stderr).contains(&envelope));
        output.status.success()
    };
    let path = dest.join(format!("{id}.key"));
    fs::set_permissions(&dest, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!recover(&key));
    fs::set_permissions(&dest, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!recover(&[43; 32]));
    assert!(!path.exists());
    assert!(recover(&key));
    assert_eq!(fs::read_to_string(&path).unwrap(), STANDARD.encode(key));
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    fs::write(&path, "existing").unwrap();
    assert!(!recover(&key));
    assert_eq!(fs::read_to_string(path).unwrap(), "existing");
}
