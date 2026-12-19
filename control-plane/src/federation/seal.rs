//! The machine's key and the seal on work iii cloud sends (§7.3, §7.11).
//!
//! HPKE (RFC 9180), base mode, DHKEM(X25519, HKDF-SHA256), HKDF-SHA256,
//! AES-256-GCM. `info` is `iii-fleet-work-v1`; `aad` is
//! `<work_id>:<machine_id>:<kind>` with the machine id iii cloud gave. Keys and
//! the sealed parts are base64url without padding. The private key lives in
//! `settings` only and is never returned by anything.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use hpke::aead::AesGcm256;
use hpke::kdf::HkdfSha256;
use hpke::kem::X25519HkdfSha256;
use hpke::{Deserializable, Kem, OpModeR, Serializable, single_shot_open};
use rand::SeedableRng;

use crate::store::{Result, Store};

pub const INFO: &[u8] = b"iii-fleet-work-v1";
/// The most the sealed input may weigh once opened.
pub const MAX_INPUT: usize = 64 * 1024;
const SECRET: &str = "machine_secret_key";
const PUBLIC: &str = "machine_public_key";

/// Why a seal did not open.
#[derive(Debug, PartialEq, Eq)]
pub enum OpenError {
    /// The parts are not what the format says (encoding, size).
    Malformed,
    /// The cipher refused: another key, other parts or a changed byte.
    Refused,
}

/// Makes the pair on the first start; a database that is erased is a new machine.
pub fn ensure_keys(store: &Store) -> Result<()> {
    if store.setting(SECRET)?.is_some() && store.setting(PUBLIC)?.is_some() {
        return Ok(());
    }
    let mut rng = rand::rngs::StdRng::try_from_os_rng()
        .map_err(|e| crate::store::StoreError(e.to_string()))?;
    let (secret, public) = X25519HkdfSha256::gen_keypair(&mut rng);
    store.set_setting(SECRET, &B64.encode(secret.to_bytes()))?;
    store.set_setting(PUBLIC, &B64.encode(public.to_bytes()))?;
    Ok(())
}

pub fn public_key(store: &Store) -> Option<String> {
    store.setting(PUBLIC).ok().flatten()
}

/// The aad of §7.11.
pub fn aad(work_id: &str, machine_id: &str, kind: &str) -> String {
    format!("{work_id}:{machine_id}:{kind}")
}

/// Opens `enc`/`ct` with the secret key (base64url) for the given aad.
pub fn open_with(
    secret_b64: &str,
    enc_b64: &str,
    ct_b64: &str,
    aad: &str,
    info: &[u8],
) -> std::result::Result<Vec<u8>, OpenError> {
    let decode = |text: &str| B64.decode(text).map_err(|_| OpenError::Malformed);
    let secret = <X25519HkdfSha256 as Kem>::PrivateKey::from_bytes(&decode(secret_b64)?)
        .map_err(|_| OpenError::Malformed)?;
    let encapped = <X25519HkdfSha256 as Kem>::EncappedKey::from_bytes(&decode(enc_b64)?)
        .map_err(|_| OpenError::Malformed)?;
    let ct = decode(ct_b64)?;
    if ct.len() > MAX_INPUT + 16 {
        return Err(OpenError::Malformed);
    }
    single_shot_open::<AesGcm256, HkdfSha256, X25519HkdfSha256>(
        &OpModeR::Base,
        &secret,
        &encapped,
        info,
        &ct,
        aad.as_bytes(),
    )
    .map_err(|_| OpenError::Refused)
}

/// Opens the work of §7.11 with this machine's key.
pub fn open(
    store: &Store,
    work_id: &str,
    machine_id: &str,
    kind: &str,
    enc: &str,
    ct: &str,
) -> std::result::Result<Vec<u8>, OpenError> {
    let secret = store
        .setting(SECRET)
        .ok()
        .flatten()
        .ok_or(OpenError::Refused)?;
    open_with(&secret, enc, ct, &aad(work_id, machine_id, kind), INFO)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hpke::{OpModeS, single_shot_seal};
    use serde_json::Value;

    fn fixture(name: &str) -> Value {
        let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn the_rfc_9180_vector_opens() {
        let v = fixture("hpke-base-x25519-sha256-aes256gcm.json");
        let first = &v["encryptions"][0];
        let opened = open_with(
            &B64.encode(hex(v["skRm"].as_str().unwrap())),
            &B64.encode(hex(v["enc"].as_str().unwrap())),
            &B64.encode(hex(first["ct"].as_str().unwrap())),
            std::str::from_utf8(&hex(first["aad"].as_str().unwrap())).unwrap(),
            &hex(v["info"].as_str().unwrap()),
        )
        .unwrap();
        assert_eq!(opened, hex(first["pt"].as_str().unwrap()));
    }

    #[test]
    fn the_browsers_fixture_opens_for_its_machine_and_for_no_other_binding() {
        let v = fixture("sealed-v1.json");
        let secret = v["recipient"]["private_key"].as_str().unwrap();
        let (enc, ct) = (
            v["sealed"]["enc"].as_str().unwrap(),
            v["sealed"]["ct"].as_str().unwrap(),
        );
        let (work, machine, kind) = (
            v["work_id"].as_str().unwrap(),
            v["machine_id"].as_str().unwrap(),
            v["kind"].as_str().unwrap(),
        );
        let opened = open_with(secret, enc, ct, &aad(work, machine, kind), INFO).unwrap();
        assert_eq!(
            String::from_utf8(opened).unwrap(),
            v["input"].as_str().unwrap()
        );
        // Another machine, kind or order is another aad: the cipher refuses.
        for wrong in [
            aad(work, "another-machine", kind),
            aad(work, machine, "agent.session"),
            aad("another-order", machine, kind),
        ] {
            assert_eq!(
                open_with(secret, enc, ct, &wrong, INFO),
                Err(OpenError::Refused)
            );
        }
        assert_eq!(
            open_with(secret, enc, ct, &aad(work, machine, kind), b"another-info"),
            Err(OpenError::Refused)
        );
        // A changed byte, and parts that are not base64url at all.
        let mut bytes = B64.decode(ct).unwrap();
        bytes[0] ^= 1;
        assert_eq!(
            open_with(
                secret,
                enc,
                &B64.encode(bytes),
                &aad(work, machine, kind),
                INFO
            ),
            Err(OpenError::Refused)
        );
        assert_eq!(
            open_with(secret, "***", ct, "x", INFO),
            Err(OpenError::Malformed)
        );
    }

    #[test]
    fn a_machine_opens_what_is_sealed_to_its_own_key_and_the_key_stays_after_a_restart() {
        let store = Store::open_in_memory().unwrap();
        ensure_keys(&store).unwrap();
        let public = public_key(&store).unwrap();
        ensure_keys(&store).unwrap();
        assert_eq!(
            public_key(&store).as_deref(),
            Some(public.as_str()),
            "the pair is made once"
        );
        let pk = <X25519HkdfSha256 as Kem>::PublicKey::from_bytes(&B64.decode(&public).unwrap())
            .unwrap();
        let mut rng = rand::rngs::StdRng::try_from_os_rng().unwrap();
        let (encapped, ct) = single_shot_seal::<AesGcm256, HkdfSha256, X25519HkdfSha256, _>(
            &OpModeS::Base,
            &pk,
            INFO,
            b"{\"command\":\"ls\"}",
            aad("w", "m", "shell.job").as_bytes(),
            &mut rng,
        )
        .unwrap();
        let opened = open(
            &store,
            "w",
            "m",
            "shell.job",
            &B64.encode(encapped.to_bytes()),
            &B64.encode(ct),
        )
        .unwrap();
        assert_eq!(opened, b"{\"command\":\"ls\"}");
    }
}
