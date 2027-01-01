//! A proof for one notification switch. The console server supplies the time and nonce.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hmac::{Hmac, Mac};
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub const FIELD: &str = "console_proof";
const DOMAIN: &[u8] = b"iii-notifications/console/v1\0";
const LIFETIME: Duration = Duration::from_secs(30);
const CLOCK_SKEW: Duration = Duration::from_secs(5);
/// Longest time a proof can count. Measure this with the worker's monotonic clock.
pub const WINDOW: Duration = LIFETIME.saturating_add(CLOCK_SKEW);

pub fn takes_proof(function_id: &str) -> bool {
    matches!(
        function_id,
        "notifications::settings::set" | "notifications::settings::questions"
    )
}

/// Both sides have already taken out the proof. The engine stamps the caller
/// on the outer object only. Sort objects even inside arrays, keeping array order.
fn payload_hash(payload: &mut Value) -> Option<[u8; 32]> {
    payload.as_object_mut()?.remove("_caller_worker_id");
    payload.sort_all_objects();
    Some(Sha256::digest(serde_json::to_vec(payload).ok()?).into())
}

fn mac(
    token: &str,
    function_id: &str,
    hash: &[u8; 32],
    issued_ns: u64,
    nonce: Uuid,
) -> Option<Hmac<Sha256>> {
    if !super::is_token(token) || !takes_proof(function_id) {
        return None;
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(token.as_bytes()).ok()?;
    mac.update(DOMAIN);
    // Only the function id varies in length. The rest takes 32, 8 and 16 bytes.
    mac.update(&(function_id.len() as u64).to_be_bytes());
    mac.update(function_id.as_bytes());
    mac.update(hash);
    mac.update(&issued_ns.to_be_bytes());
    mac.update(nonce.as_bytes());
    Some(mac)
}

/// Replace both reserved fields with the console's own proof, or leave both out.
pub fn sign(
    payload: &mut Value,
    token: Option<&str>,
    function_id: &str,
    now: SystemTime,
    nonce: Uuid,
) {
    let Some(fields) = payload.as_object_mut() else {
        return;
    };
    fields.remove("console_token");
    fields.remove(FIELD);
    let proof = token.and_then(|token| {
        let elapsed = now.duration_since(UNIX_EPOCH).ok()?;
        let issued_ns = u64::try_from(elapsed.as_nanos()).ok()?;
        let hash = payload_hash(payload)?;
        let mac = mac(token, function_id, &hash, issued_ns, nonce)?;
        let tag = mac.finalize().into_bytes();
        Some(format!("{issued_ns}.{}.{tag:x}", nonce.simple()))
    });
    if let Some(proof) = proof {
        payload[FIELD] = Value::String(proof);
    }
}

/// A claim and the hash of the request it arrived on. Only `verify` checks it.
pub struct Proof {
    issued_ns: u64,
    nonce: Uuid,
    tag: [u8; 32],
    hash: [u8; 32],
}

impl Proof {
    /// Take the proof before reading the typed fields, including when malformed.
    pub fn take(payload: &mut Value) -> Option<Self> {
        let field = payload.as_object_mut()?.remove(FIELD)?;
        let text = field.as_str()?;
        // At most 20 decimal digits, two dots, a simple UUID and a SHA256 tag.
        if text.len() > 20 + 2 + 32 + 64 {
            return None;
        }
        let (time, rest) = text.split_once('.')?;
        let (number, hex) = rest.split_once('.')?;
        if number.len() != 32 || hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut tag = [0; 32];
        for (i, byte) in tag.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
        }
        Some(Self {
            issued_ns: time.parse().ok()?,
            nonce: Uuid::parse_str(number).ok()?,
            tag,
            hash: payload_hash(payload)?,
        })
    }

    /// On success the worker must claim this nonce once and keep it for `WINDOW`.
    /// Compare with the start time only while a call from before startup could
    /// still count, so a wall clock adjustment cannot disable later switches.
    pub fn verify(
        &self,
        token: &str,
        function_id: &str,
        now: SystemTime,
        started: SystemTime,
        uptime: Duration,
    ) -> Option<Uuid> {
        let issued = UNIX_EPOCH.checked_add(Duration::from_nanos(self.issued_ns))?;
        if (uptime < WINDOW && issued < started)
            || issued > now.checked_add(CLOCK_SKEW)?
            || now > issued.checked_add(LIFETIME)?
        {
            return None;
        }
        mac(token, function_id, &self.hash, self.issued_ns, self.nonce)?
            .verify_slice(&self.tag)
            .ok()?;
        Some(self.nonce)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const SET: &str = "notifications::settings::set";
    const QUESTIONS: &str = "notifications::settings::questions";
    const NONCE: Uuid = Uuid::from_u128(0x00112233445566778899aabbccddeeff);

    fn issued() -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_800_000_000)
    }

    fn signed() -> Value {
        let mut payload = json!({
            "mode": "off", "all": true, "except": [{"topic": "done", "says": "still tell me"}]
        });
        sign(&mut payload, Some(TOKEN), SET, issued(), NONCE);
        payload
    }

    #[test]
    fn the_format_and_order_of_keys() {
        let original = signed();
        let expected = concat!(
            "1800000000000000000.00112233445566778899aabbccddeeff.",
            "312d5096f9c742f0d7d11ff4c705bf4ff0885a4ba498755734c115e79b20306b"
        );
        assert_eq!(original[FIELD], expected);
        let mut reordered = json!({
            "except": [{"says": "still tell me", "topic": "done"}],
            "all": true, "mode": "off", "_caller_worker_id": "browser:1",
            "console_proof": original[FIELD]
        });
        let proof = Proof::take(&mut reordered).unwrap();
        let check = |token: &str, id: &str| proof.verify(token, id, issued(), UNIX_EPOCH, WINDOW);
        assert_eq!(check(TOKEN, SET), Some(NONCE));
        assert_eq!(check(TOKEN, QUESTIONS), None);
        assert_eq!(check(&TOKEN.replace("f0", "f1"), SET), None);
    }

    #[test]
    fn every_other_field_counts() {
        let mut changed = signed();
        changed["mode"] = "on".into();
        let mut extra = signed();
        extra["_caller_namespace"] = "local".into();
        let mut nested = signed();
        nested["except"][0]["_caller_worker_id"] = "another".into();
        let mut nested_proof = signed();
        nested_proof["except"][0][FIELD] = "another".into();
        for mut payload in [changed, extra, nested, nested_proof] {
            let proof = Proof::take(&mut payload).unwrap();
            let checked = proof.verify(TOKEN, SET, issued(), UNIX_EPOCH, WINDOW);
            assert_eq!(checked, None);
        }
    }

    #[test]
    fn the_time_and_nonce_are_signed_too() {
        let mut proof = Proof::take(&mut signed()).unwrap();
        let check = |proof: &Proof| proof.verify(TOKEN, SET, issued(), UNIX_EPOCH, WINDOW);
        proof.issued_ns += 1_000_000;
        assert_eq!(check(&proof), None);
        proof.issued_ns -= 1_000_000;
        proof.nonce = Uuid::nil();
        assert_eq!(check(&proof), None);
    }

    #[test]
    fn only_since_start_and_within_the_time_window() {
        let proof = Proof::take(&mut signed()).unwrap();
        let valid = |now, start| {
            proof
                .verify(TOKEN, SET, now, start, Duration::ZERO)
                .is_some()
        };
        let tick = Duration::from_millis(1);
        assert!(valid(issued() + LIFETIME, issued()));
        assert!(!valid(issued() + LIFETIME + tick, issued()));
        assert!(valid(issued() - CLOCK_SKEW, UNIX_EPOCH));
        assert!(!valid(issued() - CLOCK_SKEW - tick, UNIX_EPOCH));
        assert!(!valid(issued() + tick, issued() + tick));
    }
}
