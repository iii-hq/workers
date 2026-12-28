//! A sign-in tied to a key: the `nonce` of its ID token stands for a public key the reader gave.
//!
//! An ID token names the app it was made for and nobody who may use it. Whoever holds the private key can show that this
//! one is theirs, and a stranger who got hold of it can't.
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::error::{OauthError, Res, Trouble};
use crate::secret::Secret;
use crate::store::IdToken;
use crate::tokens::unix_now;

/// Whoever reads the token hashes the same text. Another form of it needs another name.
const PREFIX: &str = "iii-oauth-key-v1";

/// The `nonce` for a key: `base64url(SHA-256("iii-oauth-key-v1\n" + bind_key))`, without padding.
#[derive(Clone, Debug, PartialEq)]
pub struct Bound {
    pub nonce: String,
    /// The worker that asked, for the person to see.
    pub reader: String,
}

impl Bound {
    pub fn new(reader: &str, bind_key: &str) -> Res<Self> {
        let visible = bind_key.chars().all(|c| c.is_ascii_graphic());
        if !(32..=2_048).contains(&bind_key.len()) || !visible {
            return Err(OauthError::invalid(
                "`bind_key` is a public key as text: 32 to 2048 visible ASCII characters without a space",
            ));
        }
        let digest = Sha256::digest(format!("{PREFIX}\n{bind_key}"));
        Ok(Self {
            nonce: URL_SAFE_NO_PAD.encode(digest),
            reader: reader.to_owned(),
        })
    }

    /// Whether the ID token of the finished sign-in carries the `nonce`, and is this provider's for this app alone.
    pub fn check(
        &self,
        id_token: Option<&Secret>,
        issuer: &str,
        client_id: &str,
    ) -> Result<(), Trouble> {
        let id_token = id_token.cloned().and_then(IdToken::read);
        let fits = id_token.is_some_and(|id_token| {
            id_token.is_alive(unix_now())
                && id_token.claims().is_some_and(|claims: Claims| {
                    claims.nonce.as_deref() == Some(&self.nonce)
                        && claims.iss == issuer
                        && claims.aud.is_only(client_id)
                })
        });
        match fits {
            true => Ok(()),
            false => Err(Trouble::NotBound),
        }
    }
}

#[derive(Deserialize)]
struct Claims {
    iss: String,
    aud: Audience,
    nonce: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}

impl Audience {
    fn is_only(&self, client_id: &str) -> bool {
        match self {
            Self::One(one) => one == client_id,
            Self::Many(all) => matches!(all.as_slice(), [one] if one == client_id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const KEY: &str = "MCowBQYDK2VwAyEAmade-up-public-key";

    fn check(bound: &Bound, field: &str, value: Value) -> Result<(), Trouble> {
        let mut claims = json!({
            "iss": "https://as.example", "aud": "app", "nonce": bound.nonce,
            "exp": unix_now() + 600,
        });
        claims[field] = value;
        let claims = URL_SAFE_NO_PAD.encode(claims.to_string());
        let token = Secret::new(format!("e30.{claims}.c2ln"));
        bound.check(Some(&token), "https://as.example", "app")
    }

    #[test]
    fn the_nonce_is_the_one_a_server_works_out() {
        // printf 'iii-oauth-key-v1\nMCowBQYDK2VwAyEAmade-up-public-key' | openssl dgst -sha256 -binary | basenc --base64url
        let bound = Bound::new("identity-oidc", KEY).unwrap();
        assert_eq!(bound.nonce, "ksAUg3mkaaQUi4j6_oiUpGf4mNt8HdKH12WlUXUN5os");
    }

    #[test]
    fn only_the_providers_word_for_this_key_counts() {
        let bound = Bound::new("identity-oidc", KEY).unwrap();
        assert_eq!(check(&bound, "aud", json!(["app"])), Ok(()));
        let other = Bound::new("identity-oidc", &format!("{KEY}2")).unwrap();
        for (field, value) in [
            ("nonce", Value::Null),
            ("nonce", json!("another")),
            ("nonce", json!(other.nonce)),
            ("nonce", json!(KEY)),
            ("iss", json!("https://as.example/")),
            ("aud", json!("other")),
            ("aud", json!(["app", "other"])),
            ("aud", json!([])),
            ("exp", json!(unix_now() - 1)),
        ] {
            let refused = check(&bound, field, value.clone());
            assert_eq!(refused, Err(Trouble::NotBound), "{field}: {value}");
        }
        let none = bound.check(None, "https://as.example", "app");
        assert_eq!(none, Err(Trouble::NotBound));
    }

    #[test]
    fn a_key_is_one_word_of_text() {
        let long = "x".repeat(2_049);
        for key in [
            "",
            "short",
            "with a space in it, and long enough",
            &format!("{KEY}\n"),
            &long,
        ] {
            assert!(Bound::new("r", key).is_err(), "{key}");
        }
    }
}
