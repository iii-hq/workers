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
use hpke::{
    Deserializable, Kem, OpModeR, OpModeS, Serializable, single_shot_open, single_shot_seal,
};

use crate::store::{Result, Store};

pub const INFO: &[u8] = b"iii-fleet-work-v1";
/// The chat (§3.2) uses the same suite in auth mode (RFC 9180 §5.1.3), under an `info` of its own,
/// so a chat cipher never opens as work and work never opens as chat.
pub const CHAT_INFO: &[u8] = b"iii-fleet-chat-v1";
/// The names of the work ([`super::names`]): the chat's suite and keys under an `info` of its own,
/// so a set of names never opens as a chat frame or as work.
pub const NAMES_INFO: &[u8] = b"iii-fleet-names-v1";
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
    let (secret, public) = X25519HkdfSha256::gen_keypair();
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

/// The aad of a request the browser sealed (§3.2).
pub fn chat_request_aad(msg_id: &str, machine_id: &str, key_id: &str) -> String {
    format!("chat:{msg_id}:{machine_id}:{key_id}")
}

/// The aad of a frame the machine sealed (§3.2).
pub fn chat_frame_aad(frame_id: &str, machine_id: &str, key_id: &str) -> String {
    format!("frame:{frame_id}:{machine_id}:{key_id}")
}

/// The aad of one part of a browser's set of names: `local_id` is this machine's own id (the one
/// in its view), the numbers are decimal without leading zeros.
pub fn names_aad(local_id: &str, key_id: &str, rev: i64, part: usize, of: usize) -> String {
    format!("names:{local_id}:{key_id}:{rev}:{part}:{of}")
}

/// Why a seal was not made.
#[derive(Debug, PartialEq, Eq)]
pub enum SealError {
    /// A key is not a key (encoding, size).
    Malformed,
    /// The plaintext passes [`MAX_INPUT`].
    TooLarge,
    /// The cipher failed.
    Failed,
}

/// Seals `plaintext` for `recipient_public` in auth mode, proving `sender_secret`/`sender_public`
/// (all base64url). Returns `(enc, ct)` in base64url.
pub fn seal_auth(
    sender_secret_b64: &str,
    sender_public_b64: &str,
    recipient_public_b64: &str,
    plaintext: &[u8],
    aad: &str,
    info: &[u8],
) -> std::result::Result<(String, String), SealError> {
    if plaintext.len() > MAX_INPUT {
        return Err(SealError::TooLarge);
    }
    let decode = |text: &str| B64.decode(text).map_err(|_| SealError::Malformed);
    let secret = <X25519HkdfSha256 as Kem>::PrivateKey::from_bytes(&decode(sender_secret_b64)?)
        .map_err(|_| SealError::Malformed)?;
    let public = <X25519HkdfSha256 as Kem>::PublicKey::from_bytes(&decode(sender_public_b64)?)
        .map_err(|_| SealError::Malformed)?;
    let recipient =
        <X25519HkdfSha256 as Kem>::PublicKey::from_bytes(&decode(recipient_public_b64)?)
            .map_err(|_| SealError::Malformed)?;
    let (encapped, ct) = single_shot_seal::<AesGcm256, HkdfSha256, X25519HkdfSha256>(
        &OpModeS::Auth((secret, public)),
        &recipient,
        info,
        plaintext,
        aad.as_bytes(),
    )
    .map_err(|_| SealError::Failed)?;
    Ok((B64.encode(encapped.to_bytes()), B64.encode(ct)))
}

/// Opens, in auth mode, what `sender_public` (base64url) sealed for the holder of `secret`.
pub fn open_auth(
    secret_b64: &str,
    sender_public_b64: &str,
    enc_b64: &str,
    ct_b64: &str,
    aad: &str,
    info: &[u8],
) -> std::result::Result<Vec<u8>, OpenError> {
    let decode = |text: &str| B64.decode(text).map_err(|_| OpenError::Malformed);
    let secret = <X25519HkdfSha256 as Kem>::PrivateKey::from_bytes(&decode(secret_b64)?)
        .map_err(|_| OpenError::Malformed)?;
    let sender = <X25519HkdfSha256 as Kem>::PublicKey::from_bytes(&decode(sender_public_b64)?)
        .map_err(|_| OpenError::Malformed)?;
    let encapped = <X25519HkdfSha256 as Kem>::EncappedKey::from_bytes(&decode(enc_b64)?)
        .map_err(|_| OpenError::Malformed)?;
    let ct = decode(ct_b64)?;
    if ct.len() > MAX_INPUT + 16 {
        return Err(OpenError::Malformed);
    }
    single_shot_open::<AesGcm256, HkdfSha256, X25519HkdfSha256>(
        &OpModeR::Auth(sender),
        &secret,
        &encapped,
        info,
        &ct,
        aad.as_bytes(),
    )
    .map_err(|_| OpenError::Refused)
}

/// Opens a chat request this machine's browser key sealed (§3.2).
pub fn open_chat_request(
    store: &Store,
    browser_public: &str,
    (msg_id, machine_id, key_id): (&str, &str, &str),
    enc: &str,
    ct: &str,
) -> std::result::Result<Vec<u8>, OpenError> {
    let secret = store
        .setting(SECRET)
        .ok()
        .flatten()
        .ok_or(OpenError::Refused)?;
    open_auth(
        &secret,
        browser_public,
        enc,
        ct,
        &chat_request_aad(msg_id, machine_id, key_id),
        CHAT_INFO,
    )
}

/// Seals a chat frame for a browser's key, proving this machine's key (§3.2).
pub fn seal_chat_frame(
    store: &Store,
    browser_public: &str,
    (frame_id, machine_id, key_id): (&str, &str, &str),
    plaintext: &[u8],
) -> std::result::Result<(String, String), SealError> {
    let (Some(secret), Some(public)) = (
        store.setting(SECRET).ok().flatten(),
        store.setting(PUBLIC).ok().flatten(),
    ) else {
        return Err(SealError::Failed);
    };
    seal_auth(
        &secret,
        &public,
        browser_public,
        plaintext,
        &chat_frame_aad(frame_id, machine_id, key_id),
        CHAT_INFO,
    )
}

/// Seals one part of a browser's set of names, proving this machine's key.
pub fn seal_names(
    store: &Store,
    browser_public: &str,
    aad: &str,
    plaintext: &[u8],
) -> std::result::Result<(String, String), SealError> {
    let (Some(secret), Some(public)) = (
        store.setting(SECRET).ok().flatten(),
        store.setting(PUBLIC).ok().flatten(),
    ) else {
        return Err(SealError::Failed);
    };
    seal_auth(&secret, &public, browser_public, plaintext, aad, NAMES_INFO)
}

/// The fingerprint a person compares between two screens: the first 8 bytes of SHA-256 over the
/// raw 32-byte public key, lowercase hex, in four groups of four separated by spaces.
pub fn fingerprint(public_key_b64: &str) -> Option<String> {
    use sha2::{Digest, Sha256};
    let raw = B64.decode(public_key_b64).ok().filter(|b| b.len() == 32)?;
    let hex: String = Sha256::digest(&raw)[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Some(
        hex.as_bytes()
            .chunks(4)
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// Whether `text` is a base64url X25519 public key.
pub fn is_public_key(text: &str) -> bool {
    B64.decode(text).ok().is_some_and(|bytes| {
        <X25519HkdfSha256 as Kem>::PublicKey::from_bytes(&bytes).is_ok() && bytes.len() == 32
    })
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
        let (encapped, ct) = single_shot_seal::<AesGcm256, HkdfSha256, X25519HkdfSha256>(
            &OpModeS::Base,
            &pk,
            INFO,
            b"{\"command\":\"ls\"}",
            aad("w", "m", "shell.job").as_bytes(),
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

    #[test]
    fn the_rfc_9180_auth_mode_vector_opens() {
        let v = fixture("hpke-auth-x25519-sha256-aes256gcm.json");
        assert_eq!(v["mode"], 2);
        let first = &v["encryptions"][0];
        // Only the first encryption is under the sequence 0 the single-shot API uses.
        assert_eq!(first["nonce"], v["base_nonce"]);
        let secret = B64.encode(hex(v["skRm"].as_str().unwrap()));
        let enc = B64.encode(hex(v["enc"].as_str().unwrap()));
        let ct = B64.encode(hex(first["ct"].as_str().unwrap()));
        let aad = String::from_utf8(hex(first["aad"].as_str().unwrap())).unwrap();
        let info = hex(v["info"].as_str().unwrap());
        let opened = open_auth(
            &secret,
            &B64.encode(hex(v["pkSm"].as_str().unwrap())),
            &enc,
            &ct,
            &aad,
            &info,
        )
        .unwrap();
        assert_eq!(opened, hex(first["pt"].as_str().unwrap()));
        // Another sender key is another shared secret: the cipher refuses.
        let (_, stranger) = X25519HkdfSha256::gen_keypair();
        assert_eq!(
            open_auth(
                &secret,
                &B64.encode(stranger.to_bytes()),
                &enc,
                &ct,
                &aad,
                &info
            ),
            Err(OpenError::Refused)
        );
    }

    fn pair() -> (String, String) {
        let (secret, public) = X25519HkdfSha256::gen_keypair();
        (B64.encode(secret.to_bytes()), B64.encode(public.to_bytes()))
    }

    #[test]
    fn a_chat_seal_opens_only_for_its_recipient_its_sender_its_aad_and_its_info() {
        let (browser_secret, browser_public) = pair();
        let (machine_secret, machine_public) = pair();
        let aad = chat_request_aad("m1", "machine", "key");
        let (enc, ct) = seal_auth(
            &browser_secret,
            &browser_public,
            &machine_public,
            b"hello",
            &aad,
            CHAT_INFO,
        )
        .unwrap();
        let open = |sender: &str, aad: &str, info: &[u8]| {
            open_auth(&machine_secret, sender, &enc, &ct, aad, info)
        };
        assert_eq!(open(&browser_public, &aad, CHAT_INFO).unwrap(), b"hello");
        // Whoever knows both public keys but not the browser's private key cannot speak for it.
        let (_, forger) = pair();
        assert_eq!(open(&forger, &aad, CHAT_INFO), Err(OpenError::Refused));
        for wrong in [
            chat_request_aad("m2", "machine", "key"),
            chat_request_aad("m1", "other-machine", "key"),
            chat_request_aad("m1", "machine", "other-key"),
            chat_frame_aad("m1", "machine", "key"),
        ] {
            assert_eq!(
                open(&browser_public, &wrong, CHAT_INFO),
                Err(OpenError::Refused),
                "{wrong}"
            );
        }
        assert_eq!(open(&browser_public, &aad, INFO), Err(OpenError::Refused));
        let (other_secret, _) = pair();
        assert_eq!(
            open_auth(&other_secret, &browser_public, &enc, &ct, &aad, CHAT_INFO),
            Err(OpenError::Refused)
        );
        // The plaintext has a ceiling of 64 KiB.
        let seal = |size: usize| {
            seal_auth(
                &browser_secret,
                &browser_public,
                &machine_public,
                &vec![0; size],
                &aad,
                CHAT_INFO,
            )
        };
        assert_eq!(seal(MAX_INPUT + 1), Err(SealError::TooLarge));
        assert!(seal(MAX_INPUT).is_ok());
        assert_eq!(
            open_auth(&machine_secret, "***", &enc, &ct, &aad, CHAT_INFO),
            Err(OpenError::Malformed)
        );
        assert!(is_public_key(&machine_public));
        assert!(!is_public_key("abc"));
        assert!(!is_public_key(&B64.encode([1u8; 31])));
    }

    #[test]
    fn chat_v1_fixture_opens_on_both_sides_and_only_for_its_binding() {
        let v = fixture("chat-v1.json");
        for side in ["machine", "browser"] {
            assert_eq!(
                fingerprint(v[side]["public_key"].as_str().unwrap()).as_deref(),
                v[side]["fingerprint"].as_str(),
                "{side}"
            );
        }
        assert_eq!(fingerprint("abc"), None);
        let (machine, key) = (
            v["machine_id"].as_str().unwrap(),
            v["key_id"].as_str().unwrap(),
        );
        let (ms, mp) = (
            v["machine"]["private_key"].as_str().unwrap(),
            v["machine"]["public_key"].as_str().unwrap(),
        );
        let (bs, bp) = (
            v["browser"]["private_key"].as_str().unwrap(),
            v["browser"]["public_key"].as_str().unwrap(),
        );
        // The same, for a page read back (D-80).
        for (part, aad_of, secret, sender) in [
            (
                "request",
                chat_request_aad as fn(&str, &str, &str) -> String,
                ms,
                bp,
            ),
            ("frame", chat_frame_aad, bs, mp),
        ] {
            let sealed = &v["earlier"][part];
            let id = sealed["id"].as_str().unwrap();
            let (enc, ct) = (
                sealed["sealed"]["enc"].as_str().unwrap(),
                sealed["sealed"]["ct"].as_str().unwrap(),
            );
            let opened = open_auth(
                secret,
                sender,
                enc,
                ct,
                &aad_of(id, machine, key),
                CHAT_INFO,
            );
            let said = sealed["plaintext"].as_str().unwrap();
            assert_eq!(opened.unwrap(), said.as_bytes(), "{part}");
        }
        // Browser to machine: the machine opens what the browser sealed.
        let r = &v["request"];
        let aad = chat_request_aad(r["msg_id"].as_str().unwrap(), machine, key);
        assert_eq!(aad, r["aad"].as_str().unwrap());
        let (enc, ct) = (
            r["sealed"]["enc"].as_str().unwrap(),
            r["sealed"]["ct"].as_str().unwrap(),
        );
        let opened = open_auth(ms, bp, enc, ct, &aad, CHAT_INFO).unwrap();
        assert_eq!(opened, r["plaintext"].as_str().unwrap().as_bytes());
        assert_eq!(
            open_auth(ms, mp, enc, ct, &aad, CHAT_INFO),
            Err(OpenError::Refused)
        );
        // Machine to browser: the browser opens what the machine sealed.
        let f = &v["frame"];
        let aad = chat_frame_aad(f["frame_id"].as_str().unwrap(), machine, key);
        assert_eq!(aad, f["aad"].as_str().unwrap());
        let (enc, ct) = (
            f["sealed"]["enc"].as_str().unwrap(),
            f["sealed"]["ct"].as_str().unwrap(),
        );
        let opened = open_auth(bs, mp, enc, ct, &aad, CHAT_INFO).unwrap();
        assert_eq!(opened, f["plaintext"].as_str().unwrap().as_bytes());
        assert_eq!(
            open_auth(bs, bp, enc, ct, &aad, CHAT_INFO),
            Err(OpenError::Refused)
        );
        let other = chat_frame_aad(f["frame_id"].as_str().unwrap(), "other-machine", key);
        assert_eq!(
            open_auth(bs, mp, enc, ct, &other, CHAT_INFO),
            Err(OpenError::Refused)
        );
        assert_eq!(
            open_auth(bs, mp, enc, ct, &aad, INFO),
            Err(OpenError::Refused)
        );
    }

    /// The sets of names both sides keep: the second also says what iii cloud runs (§6.1.5), and the third
    /// what a request would lose, what a fix changed, when a folder was counted, what was decided and which
    /// channels call the person.
    const NAMES_FIXTURES: [&str; 3] = [
        "names-v1.json",
        "names-v1-places.json",
        "names-v1-details.json",
    ];

    /// The parts of a set of names as `(aad, plaintext)`, made from its ids.
    fn names_parts(v: &Value) -> Vec<(String, String)> {
        let (local, key, rev) = (
            v["local_id"].as_str().unwrap(),
            v["key_id"].as_str().unwrap(),
            v["rev"].as_i64().unwrap(),
        );
        let parts = v["parts"].as_array().unwrap();
        parts
            .iter()
            .enumerate()
            .map(|(i, part)| {
                (
                    names_aad(local, key, rev, i, parts.len()),
                    part["plaintext"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }

    /// Seals the parts that have no `ct` yet, from the fixture's keys and plaintexts:
    /// `cargo test --lib seals_the_names_fixtures -- --ignored`. iii cloud's web keeps a copy of
    /// them, so what is sealed stays as it is.
    #[test]
    #[ignore = "writes tests/fixtures/names-v1*.json"]
    fn seals_the_names_fixtures() {
        for name in NAMES_FIXTURES {
            let mut v = fixture(name);
            let text = |side: &str, key: &str| v[side][key].as_str().unwrap().to_owned();
            let (ms, mp) = (
                text("machine", "private_key"),
                text("machine", "public_key"),
            );
            let bp = text("browser", "public_key");
            for (i, (aad, plaintext)) in names_parts(&v).into_iter().enumerate() {
                if v["parts"][i]["sealed"]["ct"] != "" {
                    continue;
                }
                let (enc, ct) =
                    seal_auth(&ms, &mp, &bp, plaintext.as_bytes(), &aad, NAMES_INFO).unwrap();
                v["parts"][i]["aad"] = Value::String(aad);
                v["parts"][i]["sealed"] = serde_json::json!({ "enc": enc, "ct": ct });
            }
            std::fs::write(
                format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR")),
                format!("{}\n", serde_json::to_string_pretty(&v).unwrap()),
            )
            .unwrap();
        }
    }

    #[test]
    fn the_names_fixtures_open_for_their_browser_and_only_as_the_part_they_are() {
        for name in NAMES_FIXTURES {
            the_fixture_opens(name);
        }
    }

    fn the_fixture_opens(name: &str) {
        let v = fixture(name);
        assert_eq!(v["info"].as_str().unwrap().as_bytes(), NAMES_INFO);
        let (bs, bp, mp) = (
            v["browser"]["private_key"].as_str().unwrap(),
            v["browser"]["public_key"].as_str().unwrap(),
            v["machine"]["public_key"].as_str().unwrap(),
        );
        let parts = names_parts(&v);
        assert_eq!(parts.len(), 2);
        let mut joined = serde_json::json!({});
        for (i, (aad, plaintext)) in parts.iter().enumerate() {
            let sealed = &v["parts"][i]["sealed"];
            assert_eq!(aad, v["parts"][i]["aad"].as_str().unwrap());
            let (enc, ct) = (
                sealed["enc"].as_str().unwrap(),
                sealed["ct"].as_str().unwrap(),
            );
            let opened = open_auth(bs, mp, enc, ct, aad, NAMES_INFO).unwrap();
            assert_eq!(opened, plaintext.as_bytes());
            // Not as the other part, not under another info, not from another sender.
            let other = &parts[1 - i].0;
            assert_eq!(
                open_auth(bs, mp, enc, ct, other, NAMES_INFO),
                Err(OpenError::Refused)
            );
            assert_eq!(
                open_auth(bs, mp, enc, ct, aad, CHAT_INFO),
                Err(OpenError::Refused)
            );
            assert_eq!(
                open_auth(bs, bp, enc, ct, aad, NAMES_INFO),
                Err(OpenError::Refused)
            );
            let body: Value = serde_json::from_slice(&opened).unwrap();
            for (field, value) in [
                ("local_id", &v["local_id"]),
                ("key_id", &v["key_id"]),
                ("rev", &v["rev"]),
                ("at", &v["rev"]),
            ] {
                assert_eq!(&body[field], value, "{field}");
            }
            assert_eq!(
                (&body["v"], &body["part"], &body["of"]),
                (&1.into(), &i.into(), &2.into())
            );
            // All but the first two are only in a part that has something to say in them.
            for map in ["names", "items", "places", "made", "fixes", "decided"] {
                for (id, value) in body[map].as_object().into_iter().flatten() {
                    joined[map][id] = value.clone();
                }
            }
            if let Some(channels) = body.get("channels") {
                joined["channels"] = channels.clone();
            }
        }
        let mut told = v["joined"].clone();
        told.as_object_mut()
            .unwrap()
            .retain(|_, map| map.as_object().is_none_or(|m| !m.is_empty()));
        assert_eq!(joined, told, "{name}");
    }
}
