//! An engine's key: X25519, thirty-two bytes, written as base64url without
//! padding.

use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hpke::{Deserializable, Kem as _, Serializable};
use zeroize::Zeroizing;

use crate::Kem;

/// These words aren't a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a key is 32 bytes in base64url, without padding")]
pub struct BadKey;

fn from_text(text: &str) -> Result<[u8; 32], BadKey> {
    let bytes = Zeroizing::new(URL_SAFE_NO_PAD.decode(text).map_err(|_| BadKey)?);
    <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| BadKey)
}

/// What an engine tells the others of its key.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PublicKey([u8; 32]);

impl PublicKey {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub(crate) fn hpke(&self) -> <Kem as hpke::Kem>::PublicKey {
        <Kem as hpke::Kem>::PublicKey::from_bytes(&self.0).expect("any 32 bytes are a public key")
    }
}

impl std::str::FromStr for PublicKey {
    type Err = BadKey;

    fn from_str(text: &str) -> Result<Self, BadKey> {
        from_text(text).map(Self)
    }
}

impl fmt::Display for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&URL_SAFE_NO_PAD.encode(self.0))
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({self})")
    }
}

/// What never leaves the engine. Its memory is cleared when it is dropped, and
/// no message shows it.
#[derive(Clone)]
pub struct SecretKey {
    secret: <Kem as hpke::Kem>::PrivateKey,
    public: PublicKey,
}

impl SecretKey {
    /// A new one, from the machine's own chance.
    pub fn generate() -> Self {
        let (secret, _) = Kem::gen_keypair();
        Self::of(secret)
    }

    pub fn from_bytes(bytes: &[u8; 32]) -> Self {
        let secret = <Kem as hpke::Kem>::PrivateKey::from_bytes(bytes);
        Self::of(secret.expect("any 32 bytes are a private key"))
    }

    pub fn from_text(text: &str) -> Result<Self, BadKey> {
        from_text(text).map(|bytes| Self::from_bytes(&Zeroizing::new(bytes)))
    }

    fn of(secret: <Kem as hpke::Kem>::PrivateKey) -> Self {
        let public = Kem::sk_to_pk(&secret).to_bytes();
        let public = PublicKey(public.as_slice().try_into().expect("it has 32 bytes"));
        Self { secret, public }
    }

    pub fn public(&self) -> &PublicKey {
        &self.public
    }

    /// For whoever keeps it.
    pub fn to_text(&self) -> Zeroizing<String> {
        let bytes = Zeroizing::new(self.secret.to_bytes().to_vec());
        Zeroizing::new(URL_SAFE_NO_PAD.encode(&*bytes))
    }

    pub(crate) fn hpke(&self) -> &<Kem as hpke::Kem>::PrivateKey {
        &self.secret
    }
}

impl fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecretKey(of {})", self.public)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_the_same_after_it_was_written() {
        let secret = SecretKey::generate();
        let again = SecretKey::from_text(&secret.to_text()).unwrap();
        assert_eq!(again.public(), secret.public());
        let public: PublicKey = secret.public().to_string().parse().unwrap();
        assert_eq!(&public, secret.public());
        assert_ne!(SecretKey::generate().public(), secret.public());
    }

    #[test]
    fn what_isnt_a_key_is_none() {
        let short = URL_SAFE_NO_PAD.encode([1; 31]);
        let padded = format!("{}=", URL_SAFE_NO_PAD.encode([1; 32]));
        for bad in ["", "abc", "***", &short, &padded] {
            assert_eq!(bad.parse::<PublicKey>(), Err(BadKey), "{bad:?}");
            assert_eq!(SecretKey::from_text(bad).err(), Some(BadKey), "{bad:?}");
        }
    }

    #[test]
    fn a_secret_isnt_shown() {
        let secret = SecretKey::from_bytes(&[7; 32]);
        let shown = format!("{secret:?}");
        assert!(!shown.contains(&*secret.to_text()), "{shown}");
        assert!(shown.contains(&secret.public().to_string()));
    }
}
