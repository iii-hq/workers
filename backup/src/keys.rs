//! Only the password is generated. The existing vault key is sealed under
//! that password and held in a separate backend item, outside all snapshots.
use crate::{
    Host,
    fault::{Explain, fault},
};
use anyhow::{Result, anyhow, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use hmac::{Hmac, Mac};
use iii_sdk::{CallRequest, IIIClient};
use rand::{RngCore, rngs::OsRng};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
};

pub struct Credentials {
    pub password: String,
    pub aws: Option<(String, String)>,
}
fn random() -> String {
    let mut bytes = [0; 32];
    OsRng.fill_bytes(&mut bytes);
    STANDARD.encode(bytes)
}

async fn request(iii: &IIIClient, op: &str, payload: Value) -> Result<Value> {
    iii.call(CallRequest {
        function_id: format!("secrets::{op}"),
        payload,
        action: None,
        timeout_ms: Some(30000),
    })
    .await
    .map_err(|error| {
        let code = error.code().unwrap_or("no code");
        fault(
            "SECRETS_FAILED",
            format!("secrets::{op} failed ({code}); check that the `secrets` worker runs and that its store answers"),
        )
    })
}

async fn secret(iii: &IIIClient, name: &str, initial: Option<String>) -> Result<String> {
    let worker = env::var("III_WORKER_NAME").unwrap_or_else(|_| "backup".into());
    let mut record = request(iii, "get", json!({"name":name})).await?;
    if record.is_null() {
        let value = initial.ok_or_else(|| {
            fault(
                "SECRET_MISSING",
                format!("the secret {name} does not exist; create it with `{worker}` as its only consumer"),
            )
        })?;
        let created = request(
            iii,
            "compare-and-set",
            json!({"name":name,"consumers":[worker],"expected":null,"value":value}),
        )
        .await?;
        ensure!(
            created["swapped"] == true,
            fault(
                "SECRETS_FAILED",
                format!("another program created the secret {name} at the same time; try again")
            )
        );
        record = request(iii, "get", json!({"name":name})).await?;
    }
    ensure!(
        record["consumers"] == json!([worker]),
        fault(
            "SECRET_SHARED",
            format!("the secret {name} must have `{worker}` as its only consumer")
        )
    );
    ensure!(
        record["backend"].as_str().is_some_and(|s| !s.is_empty()),
        fault(
            "EXTERNAL_STORE_REQUIRED",
            format!(
                "the secret {name} is stored on this machine and would be lost with it; set `secrets` to keep new secrets in another worker's store, delete {name}, then try again"
            )
        )
    );
    let reply = request(iii, "resolve", json!({"ref":format!("secret://{name}")})).await?;
    Ok(reply["value"]
        .as_str()
        .filter(|v| !v.is_empty() && !v.contains(['\r', '\n']))
        .ok_or_else(|| {
            fault(
                "SECRET_INVALID",
                format!("the secret {name} must hold one line of text"),
            )
        })?
        .to_owned())
}

fn vault(path: &Path) -> Result<(String, String)> {
    let read = || -> Result<(String, String)> {
        let v: Value = serde_json::from_slice(&fs::read(path)?)?;
        let id = v["vault_id"]
            .as_str()
            .filter(|id| id.len() == 36 && id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-'))
            .ok_or_else(|| anyhow!("invalid vault id"))?;
        let check = v["key_check"]
            .as_str()
            .ok_or_else(|| anyhow!("missing key check"))?;
        Ok((id.to_owned(), check.to_owned()))
    };
    read().explain("VAULT_UNREADABLE", || {
        "cannot read the secrets vault, vault.json".into()
    })
}

fn verify(key: &[u8], check: &str) -> Result<()> {
    ensure!(key.len() == 32, "wrong key length");
    let mut h = <Hmac<Sha256> as Mac>::new_from_slice(key)?;
    h.update(b"iii-secrets/key-check/v1");
    let actual = format!("{:x}", h.finalize().into_bytes());
    ensure!(
        actual[..16] == *check,
        fault("VAULT_KEY", "this key does not open this secrets vault")
    );
    Ok(())
}

fn cipher(password: &str) -> XChaCha20Poly1305 {
    let mut h = Sha256::new();
    h.update(b"iii backup key v1\0");
    h.update(password);
    XChaCha20Poly1305::new(&h.finalize())
}

pub fn wrap(password: &str, id: &str, key: &[u8]) -> Result<String> {
    let mut nonce = [0; 24];
    OsRng.fill_bytes(&mut nonce);
    let sealed = cipher(password)
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: key,
                aad: id.as_bytes(),
            },
        )
        .map_err(|_| anyhow!("cannot seal key"))?;
    Ok(STANDARD.encode([nonce.to_vec(), sealed].concat()))
}
pub fn unwrap(password: &str, id: &str, item: &str) -> Result<Vec<u8>> {
    let bytes = STANDARD.decode(item)?;
    ensure!(bytes.len() == 72, "invalid envelope");
    cipher(password)
        .decrypt(
            XNonce::from_slice(&bytes[..24]),
            Payload {
                msg: &bytes[24..],
                aad: id.as_bytes(),
            },
        )
        .map_err(|_| anyhow!("cannot open key"))
}

pub async fn load(iii: &IIIClient, host: &Host, repo: &str) -> Result<Credentials> {
    let password = secret(iii, "BACKUP_REPOSITORY_PASSWORD", Some(random())).await?;
    ensure!(
        STANDARD.decode(&password).is_ok_and(|key| key.len() == 32),
        fault(
            "SECRET_INVALID",
            "BACKUP_REPOSITORY_PASSWORD is not a password that this worker created; it needs 32 random bytes in Base64"
        )
    );
    // A vault that was moved leaves its old file and key behind. Backups would
    // hold those, and not the secrets in use.
    let path = host.project.join("data/secrets/vault.json");
    let status = request(iii, "status", json!({})).await?;
    let place = || {
        "the secrets vault must be data/secrets/vault.json in the project; with the project stopped, move the vault.json in use there and set `data_dir` of `secrets` back to its default in `config`, both before the next start".to_owned()
    };
    let live = status["vault_path"]
        .as_str()
        .ok_or_else(|| fault("VAULT_MOVED", place()))?;
    let real = |path: &Path| path.canonicalize().explain("VAULT_MOVED", place);
    ensure!(
        real(&host.project.join(live))? == real(&path)?,
        fault("VAULT_MOVED", place())
    );
    let (id, check) = vault(&path)?;
    let key_dir = env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        // As the secrets worker reads it.
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".config")
        });
    let file = key_dir.join("iii/secrets").join(format!("{id}.key"));
    let needed = || {
        "cannot read the vault's key file; it must be in its default place, iii/secrets in the configuration folder, and a key from III_SECRETS_KEY is not supported".to_owned()
    };
    let meta = file.symlink_metadata().explain("VAULT_KEY", needed)?;
    ensure!(
        meta.is_file() && meta.permissions().mode() & 0o077 == 0,
        fault(
            "VAULT_KEY",
            "the vault's key file must be a file that only its owner can read (mode 0600)"
        )
    );
    let text = fs::read_to_string(&file).explain("VAULT_KEY", needed)?;
    let key = STANDARD.decode(text.trim()).explain("VAULT_KEY", needed)?;
    verify(&key, &check)?;
    let envelope = secret(
        iii,
        &format!("BACKUP_VAULT_{id}"),
        Some(wrap(&password, &id, &key)?),
    )
    .await?;
    ensure!(
        unwrap(&password, &id, &envelope).is_ok_and(|kept| kept == key),
        fault(
            "VAULT_COPY",
            format!(
                "the secret BACKUP_VAULT_{id} was made with another password or key; older snapshots may need it together with the password that made it, so keep a copy of both, then delete it and try again"
            )
        )
    );
    let aws = if repo.starts_with("s3:") {
        Some((
            secret(iii, "BACKUP_ACCESS_KEY_ID", None).await?,
            secret(iii, "BACKUP_SECRET_ACCESS_KEY", None).await?,
        ))
    } else {
        None
    };
    Ok(Credentials { password, aws })
}

// Offline only. Read the repository password and the encrypted key, on a line
// each, without echoing either one.
pub fn recover(vault_path: &Path, key_dir: &Path) -> Result<()> {
    let meta = key_dir.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.permissions().mode() & 0o077 == 0,
        fault(
            "VAULT_KEY",
            "EMPTY_KEY_DIR must be a folder that only its owner can open (mode 0700)"
        )
    );
    let (id, check) = vault(vault_path)?;
    let mut data = String::new();
    std::io::stdin().take(4096).read_to_string(&mut data)?;
    let mut fields = data.lines();
    let key = unwrap(
        fields.next().unwrap_or_default(),
        &id,
        fields.next().unwrap_or_default(),
    )
    .explain("VAULT_KEY", || {
        "this password does not open this key of this vault; pipe BACKUP_REPOSITORY_PASSWORD and BACKUP_VAULT_<vault_id>, on a line each".into()
    })?;
    verify(&key, &check)?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(key_dir.join(format!("{id}.key")))
        .explain("VAULT_KEY", || {
            "cannot create the key file; one that exists is never overwritten".into()
        })?;
    file.write_all(STANDARD.encode(key).as_bytes())?;
    file.sync_all()?;
    Ok(())
}
