//! What a member's machine shows a team's server: not a bare ID token, which
//! whoever gets it could show somewhere else, but one tied to a key of the
//! machine and signed for this server alone.
//!
//! `<first>~<newest>~<key>.<claims>.<signature>`
//!
//! - `first`: the ID token of the sign-in. Its `nonce` is made of the key, so
//!   the provider's signature says that the person signed in on this machine.
//! - `newest`: the one from the last renewal, which has no such nonce, or
//!   nothing while the first is the newest.
//! - `claims`: the server (`aud`), when this was made and when it ends.
//! - `signature`: by the machine's key, over everything before it.
//!
//! So a server that a member joined can't be that member at another one,
//! whatever it told them to sign in with: it can't sign for the other server.
//! OpenPubkey does the same for SSH.
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, TimeDelta, Utc};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{OidcError, codes};

/// Before what is signed, so that a signature over something else never fits.
const SIGNED: &str = "iii-identity-oidc-v1\n";
/// The `oauth` worker's, for the nonce of a sign-in tied to a key.
const NONCE: &str = "iii-oauth-key-v1\n";
/// Two ID tokens and a little more.
const MAX_SHOWN: usize = 40 * 1024;
/// How long one counts, whatever the machine wrote.
const LASTS: TimeDelta = TimeDelta::minutes(5);
/// How far the two clocks may be apart.
const APART: TimeDelta = TimeDelta::seconds(60);

#[derive(Serialize, Deserialize)]
struct Claims {
    aud: String,
    iat: i64,
    exp: i64,
}

/// The key as the `oauth` worker gets it, to tie a sign-in to.
pub fn bind_key(key: &VerifyingKey) -> String {
    URL_SAFE_NO_PAD.encode(key.as_bytes())
}

/// The nonce it makes of that.
pub fn nonce(key: &VerifyingKey) -> String {
    nonce_of(&bind_key(key))
}

fn nonce_of(bind_key: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(format!("{NONCE}{bind_key}")))
}

/// What to show `server`, and until when it counts: five minutes, or less if
/// the newest ID token `ends` before.
pub fn show(
    key: &SigningKey,
    first: &str,
    newest: &str,
    server: &str,
    now: DateTime<Utc>,
    ends: DateTime<Utc>,
) -> (String, DateTime<Utc>) {
    let ends = ends.min(now + LASTS);
    let claims = Claims {
        aud: server.to_ascii_lowercase(),
        iat: now.timestamp(),
        exp: ends.timestamp(),
    };
    let claims = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).expect("claims serialize"));
    let newest = if newest == first { "" } else { newest };
    let key_text = bind_key(&key.verifying_key());
    let text = format!("{first}~{newest}~{key_text}.{claims}");
    let signature = key.sign(format!("{SIGNED}{text}").as_bytes());
    let signature = URL_SAFE_NO_PAD.encode(signature.to_bytes());
    (format!("{text}.{signature}"), ends)
}

/// Something a machine really signed for this server, a moment ago. Nobody
/// vouched for the ID tokens in it yet.
#[derive(Debug)]
pub struct Shown<'a> {
    pub first: &'a str,
    pub newest: &'a str,
    /// What the first ID token has to have as its nonce.
    pub nonce: String,
    /// The same as long as the machine has this key.
    pub machine: String,
    pub ends: DateTime<Utc>,
}

/// Reads what a machine showed `server`. `Err` says why not, for the log.
pub fn read<'a>(
    shown: &'a str,
    server: &str,
    now: DateTime<Utc>,
) -> Result<Shown<'a>, &'static str> {
    if shown.len() > MAX_SHOWN {
        return Err("far too long");
    }
    let (text, signature) = shown.rsplit_once('.').ok_or("no proof")?;
    let mut parts = text.split('~');
    let (Some(first), Some(newest), Some(proof), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err("no proof");
    };
    let (key, claims) = proof.split_once('.').ok_or("no proof")?;
    let bytes = |text: &str| URL_SAFE_NO_PAD.decode(text).map_err(|_| "no proof");
    let key: [u8; 32] = bytes(key)?.try_into().map_err(|_| "no key")?;
    let key = VerifyingKey::from_bytes(&key).map_err(|_| "no key")?;
    let signature = Signature::from_slice(&bytes(signature)?).map_err(|_| "no signature")?;
    key.verify_strict(format!("{SIGNED}{text}").as_bytes(), &signature)
        .map_err(|_| "not signed by the machine's key")?;
    let claims: Claims = serde_json::from_slice(&bytes(claims)?).map_err(|_| "no proof")?;
    if !claims.aud.eq_ignore_ascii_case(server) {
        return Err("made for another server");
    }
    let at = |seconds| DateTime::from_timestamp(seconds, 0).ok_or("no time");
    let (made, ends) = (at(claims.iat)?, at(claims.exp)?);
    if made > now + APART || ends + APART <= now || ends - made > LASTS {
        return Err("not from now; are the clocks right?");
    }
    let machine = Sha256::digest(key.as_bytes());
    Ok(Shown {
        first,
        newest: if newest.is_empty() { first } else { newest },
        nonce: nonce(&key),
        machine: machine[..16].iter().map(|b| format!("{b:02x}")).collect(),
        ends,
    })
}

/// A new key of this machine.
pub fn new_key() -> Result<SigningKey, OidcError> {
    let mut seed = [0u8; 32];
    getrandom::getrandom(&mut seed)
        .map_err(|_| OidcError::new(codes::CANNOT_KEEP, "this machine gives no random numbers"))?;
    Ok(SigningKey::from_bytes(&seed))
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "team-a.example.com";
    const B: &str = "team-b.example.com:8443";

    fn now() -> DateTime<Utc> {
        DateTime::from_timestamp(1_798_500_000, 0).unwrap()
    }

    fn key() -> SigningKey {
        SigningKey::from_bytes(&[7; 32])
    }

    fn shown() -> String {
        let ends = now() + TimeDelta::hours(2);
        show(&key(), "f.i.rst", "n.e.w", A, now(), ends).0
    }

    #[test]
    fn it_is_for_one_server_and_for_minutes() {
        let text = shown();
        let got = read(&text, "Team-A.example.com", now()).unwrap();
        assert_eq!((got.first, got.newest), ("f.i.rst", "n.e.w"));
        assert_eq!(got.ends, now() + LASTS);
        assert_eq!(got.machine.len(), 32);
        let ok = |server, seconds| read(&text, server, now() + TimeDelta::seconds(seconds)).is_ok();
        // Five minutes, and one for clocks that differ.
        assert!(ok(A, 359) && ok(A, -59));
        assert!(!ok(A, 360) && !ok(A, -61));
        assert!(!ok(B, 0) && !ok("", 0));
    }

    #[test]
    fn nobody_changes_it() {
        let text = shown();
        for (from, to) in [("f.i.", "g.i."), ("n.e.", "m.e."), ("~n.e.w~", "~~")] {
            let changed = text.replacen(from, to, 1);
            assert_ne!(changed, text);
            assert!(read(&changed, A, now()).is_err(), "{from}");
        }
        // Another key under the same signature.
        let public = |key: &SigningKey| bind_key(&key.verifying_key());
        let other = SigningKey::from_bytes(&[8; 32]);
        let swapped = text.replace(&public(&key()), &public(&other));
        assert_ne!(swapped, text);
        assert!(read(&swapped, A, now()).is_err());
        let long = "a".repeat(MAX_SHOWN + 1);
        for nonsense in ["", "~~", "a~b~c.d.e", "a.b.c", &long] {
            assert!(read(nonsense, A, now()).is_err());
        }
    }

    #[test]
    fn a_machine_cannot_make_one_that_lasts() {
        let claims = Claims {
            aud: A.to_owned(),
            iat: now().timestamp(),
            exp: (now() + TimeDelta::minutes(6)).timestamp(),
        };
        let claims = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
        let text = format!("f.i.rst~~{}.{claims}", bind_key(&key().verifying_key()));
        let signature = key().sign(format!("{SIGNED}{text}").as_bytes()).to_bytes();
        let text = format!("{text}.{}", URL_SAFE_NO_PAD.encode(signature));
        assert!(read(&text, A, now()).is_err());
    }

    /// The `oauth` worker works out the same: this is the agreed form.
    #[test]
    fn the_nonce_is_the_one_oauth_makes() {
        let key = key().verifying_key();
        let text = URL_SAFE_NO_PAD.encode(key.as_bytes());
        assert!((32..=2048).contains(&text.len()));
        let expected = Sha256::digest(format!("iii-oauth-key-v1\n{text}").as_bytes());
        assert_eq!(nonce(&key), URL_SAFE_NO_PAD.encode(expected));
        // And one that its own tests have, so that neither side drifts.
        assert_eq!(
            nonce_of("MCowBQYDK2VwAyEAmade-up-public-key"),
            "ksAUg3mkaaQUi4j6_oiUpGf4mNt8HdKH12WlUXUN5os"
        );
    }
}
