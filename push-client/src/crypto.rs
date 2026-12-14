//! End-to-end encryption of a push (contract §10.2, D25).
//!
//! - **Key.** 32 random bytes the app made for this engine and device, with
//!   its id `kid`. Only the app and this engine hold it.
//! - **Collapse id.** The first 16 bytes of `SHA-256(kid + "\n" + collapse)`
//!   in lowercase hex, so the relay can't link one conversation across
//!   devices.
//! - **Cipher.** AES-256-GCM with a random 12-byte nonce per message.
//! - **AAD.** `"iii-push/1\n" + kid + "\n" + kind + "\n" + collapse_id`.
//! - **Plaintext.** Canonical JSON (keys sorted, no spaces) of at most
//!   [`MAX_PLAINTEXT`] bytes: the caller's payload with `v`, `kind` and
//!   `at_ms`. A longer one has `item.summary` cut first, then `quick`
//!   dropped.
//! - **Envelope.** `{v: 1, kid, n: base64(nonce), c: base64(ciphertext +
//!   tag)}`.

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value, json};

use crate::types::{Envelope, Kind};

pub const ENVELOPE_VERSION: u8 = 1;
/// The largest plaintext: once encrypted, base64-encoded and wrapped for
/// APNs or FCM, it stays under their 4 KiB (P20).
pub const MAX_PLAINTEXT: usize = 2560;
const AAD_PREFIX: &str = "iii-push/1";
const ELLIPSIS: char = '…';

/// A device's key for this engine. Its `Debug` prints the kid only.
#[derive(Clone)]
pub struct DeviceKey {
    kid: String,
    key: [u8; 32],
}

impl std::fmt::Debug for DeviceKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceKey")
            .field("kid", &self.kid)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CryptoError {
    /// The key is not standard base64 of 32 bytes.
    BadKey,
    /// The kid is not `k1_` + 1-52 lowercase letters or digits.
    BadKid,
    /// Even with the summary cut and `quick` dropped, the plaintext is over
    /// [`MAX_PLAINTEXT`] bytes.
    TooLarge(usize),
    /// The envelope does not open with this key (tests and the e2e check).
    Open,
    /// The system's random source failed.
    Random,
}

impl std::fmt::Display for CryptoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadKey => write!(f, "key must be standard base64 of 32 bytes"),
            Self::BadKid => write!(f, "kid must be k1_ and 1-52 lowercase letters or digits"),
            Self::TooLarge(size) => write!(
                f,
                "the payload is {size} bytes once encoded, over {MAX_PLAINTEXT} even cut"
            ),
            Self::Open => write!(f, "the envelope does not open with this key"),
            Self::Random => write!(f, "the random source failed"),
        }
    }
}

impl std::error::Error for CryptoError {}

/// `k1_` + 1-52 lowercase letters or digits: the relay's rule (it refuses
/// anything else), which takes the contract's `k1_` + 16 lowercase base32.
pub fn valid_kid(kid: &str) -> bool {
    kid.strip_prefix("k1_").is_some_and(|rest| {
        (1..=52).contains(&rest.len())
            && rest
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    })
}

impl DeviceKey {
    /// From the app's kid and its base64 key.
    pub fn new(kid: &str, key_b64: &str) -> Result<Self, CryptoError> {
        if !valid_kid(kid) {
            return Err(CryptoError::BadKid);
        }
        let bytes = STANDARD
            .decode(key_b64.trim())
            .map_err(|_| CryptoError::BadKey)?;
        let key: [u8; 32] = bytes.try_into().map_err(|_| CryptoError::BadKey)?;
        Ok(Self {
            kid: kid.to_string(),
            key,
        })
    }

    pub fn kid(&self) -> &str {
        &self.kid
    }

    fn aead(&self) -> LessSafeKey {
        LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &self.key).expect("a 32-byte AES key"))
    }

    /// The collapse id this device sees for `collapse`.
    pub fn collapse_id(&self, collapse: &str) -> String {
        collapse_id(&self.kid, collapse)
    }

    /// Encrypt `plaintext` with a fresh random nonce.
    pub fn seal(
        &self,
        kind: Kind,
        collapse_id: &str,
        plaintext: &[u8],
    ) -> Result<Envelope, CryptoError> {
        let mut nonce = [0u8; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| CryptoError::Random)?;
        Ok(self.seal_with_nonce(kind, collapse_id, plaintext, nonce))
    }

    /// Encrypt `plaintext` with `nonce`. Only [`seal`](Self::seal) and the
    /// test vector call it: a nonce must never repeat under one key.
    pub fn seal_with_nonce(
        &self,
        kind: Kind,
        collapse_id: &str,
        plaintext: &[u8],
        nonce: [u8; NONCE_LEN],
    ) -> Envelope {
        let mut in_out = plaintext.to_vec();
        self.aead()
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(aad(&self.kid, kind, collapse_id)),
                &mut in_out,
            )
            .expect("AES-GCM seals any message under 64 GiB");
        Envelope {
            v: ENVELOPE_VERSION,
            kid: self.kid.clone(),
            n: STANDARD.encode(nonce),
            c: STANDARD.encode(in_out),
        }
    }

    /// Decrypt an envelope, as the app does.
    pub fn open(
        &self,
        kind: Kind,
        collapse_id: &str,
        envelope: &Envelope,
    ) -> Result<Vec<u8>, CryptoError> {
        if envelope.v != ENVELOPE_VERSION || envelope.kid != self.kid {
            return Err(CryptoError::Open);
        }
        let nonce: [u8; NONCE_LEN] = STANDARD
            .decode(&envelope.n)
            .ok()
            .and_then(|n| n.try_into().ok())
            .ok_or(CryptoError::Open)?;
        let mut in_out = STANDARD
            .decode(&envelope.c)
            .map_err(|_| CryptoError::Open)?;
        let plaintext = self
            .aead()
            .open_in_place(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(aad(&self.kid, kind, collapse_id)),
                &mut in_out,
            )
            .map_err(|_| CryptoError::Open)?;
        Ok(plaintext.to_vec())
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Lowercase hex SHA-256.
pub fn sha256_hex(data: &[u8]) -> String {
    hex(digest(&SHA256, data).as_ref())
}

/// The first 16 bytes of `SHA-256(kid + "\n" + collapse)`, in hex.
pub fn collapse_id(kid: &str, collapse: &str) -> String {
    let input = format!("{kid}\n{collapse}");
    hex(&digest(&SHA256, input.as_bytes()).as_ref()[..16])
}

/// The additional data bound to every ciphertext.
pub fn aad(kid: &str, kind: Kind, collapse_id: &str) -> Vec<u8> {
    format!("{AAD_PREFIX}\n{kid}\n{}\n{collapse_id}", kind.as_str()).into_bytes()
}

/// JSON with every object's keys sorted and no whitespace, whatever order
/// the value holds them in.
pub fn canonical_json(value: &Value) -> String {
    let mut out = String::new();
    write_canonical(value, &mut out);
    out
}

fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).expect("a string serializes"));
                out.push(':');
                write_canonical(&map[key], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&serde_json::to_string(other).expect("a scalar serializes")),
    }
}

/// The longest `item.title` and `item.subagent.name`, in characters: a
/// notification shows no more, so they are cut before the summary is.
pub const MAX_TITLE_CHARS: usize = 120;
pub const MAX_SUBAGENT_NAME_CHARS: usize = 60;

/// `text` cut to `max` characters, the last one an ellipsis.
fn cut_chars(text: &str, max: usize) -> Option<String> {
    if text.chars().count() <= max {
        return None;
    }
    let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
    cut.push(ELLIPSIS);
    Some(cut)
}

/// The plaintext of one message: `payload` with `v`, `kind` and `at_ms`
/// (which win over the payload's own), as canonical JSON of at most
/// [`MAX_PLAINTEXT`] bytes. `item.title` and `item.subagent.name` are cut
/// to [`MAX_TITLE_CHARS`] and [`MAX_SUBAGENT_NAME_CHARS`] first; a longer
/// one has `item.summary` cut (ending in "…"), then `quick` dropped; still
/// longer, it is refused.
pub fn plaintext(
    kind: Kind,
    at_ms: i64,
    payload: &Map<String, Value>,
) -> Result<String, CryptoError> {
    let mut object = payload.clone();
    object.insert("v".into(), json!(ENVELOPE_VERSION));
    object.insert("kind".into(), json!(kind.as_str()));
    object.insert("at_ms".into(), json!(at_ms));
    let mut value = Value::Object(object);
    for (pointer, max) in [
        ("/item/title", MAX_TITLE_CHARS),
        ("/item/subagent/name", MAX_SUBAGENT_NAME_CHARS),
    ] {
        if let Some(field) = value.pointer_mut(pointer)
            && let Some(cut) = field.as_str().and_then(|text| cut_chars(text, max))
        {
            *field = json!(cut);
        }
    }
    let mut encoded = canonical_json(&value);
    if encoded.len() <= MAX_PLAINTEXT {
        return Ok(encoded);
    }
    if let Some(summary) = value
        .pointer("/item/summary")
        .and_then(Value::as_str)
        .map(str::to_owned)
    {
        let mut chars: Vec<char> = summary.chars().collect();
        while encoded.len() > MAX_PLAINTEXT && !chars.is_empty() {
            // Drop characters worth the excess plus the ellipsis: a
            // character's encoded form is never shorter than its UTF-8.
            let mut to_drop = encoded.len() - MAX_PLAINTEXT + ELLIPSIS.len_utf8();
            while to_drop > 0
                && let Some(c) = chars.pop()
            {
                to_drop = to_drop.saturating_sub(c.len_utf8());
            }
            let mut cut: String = chars.iter().collect();
            cut.push(ELLIPSIS);
            value["item"]["summary"] = json!(cut);
            encoded = canonical_json(&value);
        }
    }
    if encoded.len() > MAX_PLAINTEXT
        && let Some(object) = value.as_object_mut()
        && object.remove("quick").is_some()
    {
        encoded = canonical_json(&value);
    }
    if encoded.len() > MAX_PLAINTEXT {
        return Err(CryptoError::TooLarge(encoded.len()));
    }
    Ok(encoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Contract §10.2's test vector, shared with the apps' tests.
    pub const VECTOR_KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
    pub const VECTOR_KID: &str = "k1_testvector01";
    pub const VECTOR_COLLAPSE: &str = "ses_root_demo";
    pub const VECTOR_COLLAPSE_ID: &str = "b7f96b57f1f9d2d39a9de559cbb46444";
    pub const VECTOR_PLAINTEXT: &str = r#"{"at_ms":1765630000000,"item":{"count":1,"id":"ny_demo","kind":"permission","risk":"normal","root_session_id":"ses_root_demo","session_id":"ses_root_demo","summary":"Run npm test in acme-web","title":"Pricing page review"},"kind":"alert","v":1}"#;
    pub const VECTOR_C: &str = "Mzm/EiaEJbwEU2je71NZzXLyNjq7XN9QzqXJJdmZ3mr3hjWuODChNdHREVvfeOihYgT8gk0lYwTYmsW4i6OfqHjpqWO/OEhs5AHPbzP4WJUPWiUWyar/q76dFOhZYSE++i7hGxg+0RHdpbehgDeam0dY322uFs1r1hz+3viYKrRX7OvBBlwdQq1rbCf65S/d5KiSMg8v4/9es1Jvk2TIl/FDXn6q/rOVBXjPh4FU16vlhe3AWZMzrBVkPD+n4j3i6FtvnsRwVjtgLxkKJlOcb2A492XieH7YhHFno86YPcklTsyfgL8JX3bJLqWKeaKncuw21pyNGcFOtp4frcUMY4ALuoc=";

    fn vector_key() -> DeviceKey {
        DeviceKey::new(VECTOR_KID, VECTOR_KEY).unwrap()
    }

    fn vector_nonce() -> [u8; 12] {
        let mut nonce = [0u8; 12];
        for (i, b) in nonce.iter_mut().enumerate() {
            *b = 0x64 + i as u8;
        }
        nonce
    }

    // Prevents: an app (Kotlin, Swift) that can't open what the engine
    // sends, because one side builds the collapse id, the AAD or the
    // plaintext differently.
    #[test]
    fn the_contract_test_vector_matches() {
        let key = vector_key();
        assert_eq!(key.collapse_id(VECTOR_COLLAPSE), VECTOR_COLLAPSE_ID);
        let payload = json!({"item": {"count": 1, "id": "ny_demo", "kind": "permission",
            "risk": "normal", "root_session_id": "ses_root_demo", "session_id": "ses_root_demo",
            "summary": "Run npm test in acme-web", "title": "Pricing page review"}});
        let text = plaintext(Kind::Alert, 1_765_630_000_000, payload.as_object().unwrap()).unwrap();
        assert_eq!(text, VECTOR_PLAINTEXT);
        let envelope = key.seal_with_nonce(
            Kind::Alert,
            VECTOR_COLLAPSE_ID,
            text.as_bytes(),
            vector_nonce(),
        );
        assert_eq!(envelope.n, "ZGVmZ2hpamtsbW5v");
        assert_eq!(envelope.c, VECTOR_C);
        assert_eq!(envelope.kid, VECTOR_KID);
        assert_eq!(envelope.v, 1);
        let opened = key
            .open(Kind::Alert, VECTOR_COLLAPSE_ID, &envelope)
            .unwrap();
        assert_eq!(opened, VECTOR_PLAINTEXT.as_bytes());
    }

    // Prevents: a relay or a provider swapping the kind or the conversation
    // of a ciphertext without the app noticing.
    #[test]
    fn the_aad_binds_the_kind_and_the_collapse_id() {
        let key = vector_key();
        let envelope = key.seal(Kind::Alert, VECTOR_COLLAPSE_ID, b"{}").unwrap();
        assert!(key.open(Kind::Alert, VECTOR_COLLAPSE_ID, &envelope).is_ok());
        assert_eq!(
            key.open(Kind::Clear, VECTOR_COLLAPSE_ID, &envelope),
            Err(CryptoError::Open)
        );
        assert_eq!(
            key.open(Kind::Alert, &collapse_id(VECTOR_KID, "other"), &envelope),
            Err(CryptoError::Open)
        );
        let other = DeviceKey::new(VECTOR_KID, &STANDARD.encode([7u8; 32])).unwrap();
        assert_eq!(
            other.open(Kind::Alert, VECTOR_COLLAPSE_ID, &envelope),
            Err(CryptoError::Open)
        );
    }

    #[test]
    fn every_message_gets_its_own_nonce() {
        let key = vector_key();
        let a = key.seal(Kind::Alert, VECTOR_COLLAPSE_ID, b"{}").unwrap();
        let b = key.seal(Kind::Alert, VECTOR_COLLAPSE_ID, b"{}").unwrap();
        assert_ne!(a.n, b.n);
        assert_ne!(a.c, b.c);
    }

    // Prevents: one conversation's collapse id being the same on two
    // devices, which would let the relay link them.
    #[test]
    fn collapse_ids_differ_per_key_and_conversation() {
        let a = collapse_id("k1_a", "ses_1");
        assert_eq!(a.len(), 32);
        assert!(
            a.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        assert_ne!(a, collapse_id("k1_b", "ses_1"));
        assert_ne!(a, collapse_id("k1_a", "ses_2"));
    }

    #[test]
    fn keys_and_kids_are_checked() {
        assert!(valid_kid("k1_testvector01"));
        assert!(valid_kid("k1_abcdefghijklmnop"));
        for bad in [
            "",
            "k1_",
            "k2_abc",
            "k1_ABC",
            "k1_a-b",
            &format!("k1_{}", "a".repeat(53)),
        ] {
            assert!(!valid_kid(bad), "{bad}");
        }
        assert_eq!(
            DeviceKey::new("bad", VECTOR_KEY).unwrap_err(),
            CryptoError::BadKid
        );
        for bad in ["", "AAEC", "not base64!", &STANDARD.encode([0u8; 31])] {
            assert_eq!(
                DeviceKey::new(VECTOR_KID, bad).unwrap_err(),
                CryptoError::BadKey,
                "{bad}"
            );
        }
        // Debug never prints the key.
        assert!(!format!("{:?}", vector_key()).contains("AAEC"));
    }

    #[test]
    fn canonical_json_sorts_keys_at_every_level() {
        let value = json!({"b": [{"z": 1, "a": "é\"\n"}], "a": null, "c": {"y": true, "x": 1.5}});
        assert_eq!(
            canonical_json(&value),
            r#"{"a":null,"b":[{"a":"é\"\n","z":1}],"c":{"x":1.5,"y":true}}"#
        );
    }

    // Prevents: a long request that APNs or FCM refuses (P20): the summary
    // is cut first, then the quick actions go, and the result fits.
    #[test]
    fn a_long_payload_is_cut_to_fit() {
        let quick = json!({"allow": {"function_id": "harness::ask::answer", "payload": {"x": "y"}},
            "deny": {"function_id": "harness::ask::answer", "payload": {"x": "z"}}});
        let payload = json!({"item": {"id": "ny", "summary": "é".repeat(3000)}, "quick": quick});
        let text = plaintext(Kind::Alert, 1, payload.as_object().unwrap()).unwrap();
        assert!(text.len() <= MAX_PLAINTEXT, "{}", text.len());
        let value: Value = serde_json::from_str(&text).unwrap();
        let summary = value["item"]["summary"].as_str().unwrap();
        assert!(summary.ends_with('…'));
        assert!(
            summary.chars().count() > 1000,
            "only what had to go was cut"
        );
        assert_eq!(value["quick"], quick, "quick stays when the cut is enough");

        // A payload whose other fields alone are too long: quick goes too.
        let payload = json!({"item": {"id": "x".repeat(2400), "summary": "short"},
            "quick": {"allow": {"payload": "y".repeat(400)}}});
        let text = plaintext(Kind::Update, 1, payload.as_object().unwrap()).unwrap();
        let value: Value = serde_json::from_str(&text).unwrap();
        assert!(value.get("quick").is_none());
        assert_eq!(value["item"]["summary"], "…");

        // Nothing left to cut.
        let payload = json!({"item": {"id": "x".repeat(3000)}});
        assert!(matches!(
            plaintext(Kind::Alert, 1, payload.as_object().unwrap()),
            Err(CryptoError::TooLarge(_))
        ));
    }

    // Prevents: a long title or sub-agent name eating the room the summary
    // needs, or overflowing a notification line (review item 12).
    #[test]
    fn title_and_subagent_name_are_cut_before_the_summary() {
        let payload = json!({"item": {
            "title": "t".repeat(500),
            "subagent": {"session_id": "ses_c", "name": "n".repeat(200)},
            "summary": "short",
        }});
        let text = plaintext(Kind::Alert, 1, payload.as_object().unwrap()).unwrap();
        let value: Value = serde_json::from_str(&text).unwrap();
        let title = value["item"]["title"].as_str().unwrap();
        assert_eq!(title.chars().count(), MAX_TITLE_CHARS);
        assert!(title.ends_with(ELLIPSIS));
        let name = value["item"]["subagent"]["name"].as_str().unwrap();
        assert_eq!(name.chars().count(), MAX_SUBAGENT_NAME_CHARS);
        assert_eq!(value["item"]["summary"], "short", "the summary stays whole");
        // Short ones are left alone.
        let payload = json!({"item": {"title": "Pricing page review"}});
        let text = plaintext(Kind::Alert, 1, payload.as_object().unwrap()).unwrap();
        assert!(text.contains(r#""title":"Pricing page review""#));
    }

    #[test]
    fn the_worker_sets_v_kind_and_at_ms() {
        let payload = json!({"v": 9, "kind": "evil", "at_ms": 0, "item": {}});
        let text = plaintext(Kind::Clear, 42, payload.as_object().unwrap()).unwrap();
        assert_eq!(text, r#"{"at_ms":42,"item":{},"kind":"clear","v":1}"#);
    }
}
