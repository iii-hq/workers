//! Keys: a machine signs with one and receives sealed keys with the other.
//!
//! Sealing is HPKE (RFC 9180) in base mode: DHKEM(X25519, HKDF-SHA256),
//! HKDF-SHA256, AES-256-GCM. Who sealed is not proven by the seal but by what
//! carries it, always a signed text or a key whose public half is signed.

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use hpke::aead::AesGcm256;
use hpke::kdf::HkdfSha256;
use hpke::kem::X25519HkdfSha256;
use hpke::{
    Deserializable, Kem, OpModeR, OpModeS, Serializable, single_shot_open, single_shot_seal,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{ChatError, Res, b64, hash, random, unb64, unb64_32};

type Suite = X25519HkdfSha256;

/// What a machine is to a person: one they use, or the recovery code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MachineKind {
    Machine,
    Recovery,
}

/// The public half of a machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Machine {
    /// Made from the two keys below, so an id can not name other keys.
    pub id: String,
    pub name: String,
    pub kind: MachineKind,
    /// Ed25519, base64url.
    pub sign_key: String,
    /// X25519, base64url.
    pub seal_key: String,
}

impl Machine {
    pub fn check(&self) -> Res<()> {
        if self.id != machine_id(&self.sign_key, &self.seal_key) {
            return Err(ChatError::untrusted("the machine's id is not of its keys"));
        }
        if self.name.trim().is_empty() || self.name.chars().count() > 80 {
            return Err(ChatError::invalid(
                "a machine's name has 1 to 80 characters",
            ));
        }
        Ok(())
    }
}

fn machine_id(sign_key: &str, seal_key: &str) -> String {
    let digest = hash(&[b"chat/machine/v1", sign_key.as_bytes(), seal_key.as_bytes()]);
    let short: String = digest
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(20)
        .collect();
    format!("m_{short}")
}

/// Both halves of a machine, made from one secret of 32 bytes.
#[derive(Clone)]
pub struct MachineKeys {
    seed: Zeroizing<[u8; 32]>,
    sign: SigningKey,
    seal: SealKeys,
}

impl std::fmt::Debug for MachineKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MachineKeys(…)")
    }
}

impl MachineKeys {
    pub fn generate() -> Self {
        Self::from_seed(random())
    }

    pub fn from_seed(seed: [u8; 32]) -> Self {
        let derive = |label: &[u8]| {
            let mut out = Zeroizing::new([0u8; 32]);
            hkdf::Hkdf::<sha2::Sha256>::new(Some(b"chat/machine/v1"), &seed)
                .expand(label, out.as_mut_slice())
                .expect("32 bytes is a valid length");
            out
        };
        Self {
            sign: SigningKey::from_bytes(&derive(b"sign")),
            seal: SealKeys::from_seed(*derive(b"seal")),
            seed: Zeroizing::new(seed),
        }
    }

    pub fn from_text(text: &str) -> Res<Self> {
        Ok(Self::from_seed(unb64_32(text)?))
    }

    /// The secret, for the vault.
    pub fn to_text(&self) -> Zeroizing<String> {
        Zeroizing::new(b64(self.seed.as_slice()))
    }

    pub fn machine(&self, name: &str, kind: MachineKind) -> Machine {
        let sign_key = b64(self.sign.verifying_key().as_bytes());
        let seal_key = self.seal.public();
        Machine {
            id: machine_id(&sign_key, &seal_key),
            name: name.to_owned(),
            kind,
            sign_key,
            seal_key,
        }
    }

    pub fn id(&self) -> String {
        self.machine("", MachineKind::Machine).id
    }

    pub fn sign(&self, domain: &str, text: &[u8]) -> String {
        b64(&self.sign.sign(&signed_bytes(domain, text)).to_bytes())
    }

    pub fn open(&self, sealed: &str, context: &str) -> Res<Zeroizing<Vec<u8>>> {
        self.seal.open(sealed, context)
    }
}

fn signed_bytes(domain: &str, text: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(domain.len() + text.len() + 1);
    bytes.extend_from_slice(domain.as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(text);
    bytes
}

pub fn verify(domain: &str, text: &[u8], signature: &str, sign_key: &str) -> Res<()> {
    let bad = || ChatError::untrusted("the signature does not check");
    let key = VerifyingKey::from_bytes(&unb64_32(sign_key)?).map_err(|_| bad())?;
    let signature = Signature::from_slice(&unb64(signature)?).map_err(|_| bad())?;
    key.verify_strict(&signed_bytes(domain, text), &signature)
        .map_err(|_| bad())
}

/// A pair that only receives: a machine's, or the one a person's machines share.
#[derive(Clone)]
pub struct SealKeys {
    seed: Zeroizing<[u8; 32]>,
}

impl SealKeys {
    pub fn generate() -> Self {
        Self::from_seed(random())
    }

    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self {
            seed: Zeroizing::new(seed),
        }
    }

    pub fn seed(&self) -> &[u8; 32] {
        &self.seed
    }

    fn pair(&self) -> (<Suite as Kem>::PrivateKey, <Suite as Kem>::PublicKey) {
        Suite::derive_keypair(self.seed.as_slice())
    }

    pub fn public(&self) -> String {
        b64(&self.pair().1.to_bytes())
    }

    /// Opens what [`seal`] made for this pair and the same `context`.
    pub fn open(&self, sealed: &str, context: &str) -> Res<Zeroizing<Vec<u8>>> {
        let refused = || ChatError::untrusted("the sealed key does not open here");
        let (enc, data) = sealed.split_once('.').ok_or_else(refused)?;
        let enc = <Suite as Kem>::EncappedKey::from_bytes(&unb64(enc)?).map_err(|_| refused())?;
        single_shot_open::<AesGcm256, HkdfSha256, Suite>(
            &OpModeR::Base,
            &self.pair().0,
            &enc,
            context.as_bytes(),
            &unb64(data)?,
            &[],
        )
        .map(Zeroizing::new)
        .map_err(|_| refused())
    }
}

/// Seals `plain` to the holder of `seal_key`. `context` says what it is and for whom: it opens only with the same.
pub fn seal(seal_key: &str, context: &str, plain: &[u8]) -> Res<String> {
    let bad = |_| ChatError::invalid("not a key that things are sealed to");
    let public = <Suite as Kem>::PublicKey::from_bytes(&unb64(seal_key)?).map_err(bad)?;
    let (enc, data) = single_shot_seal::<AesGcm256, HkdfSha256, Suite>(
        &OpModeS::Base,
        &public,
        context.as_bytes(),
        plain,
        &[],
    )
    .map_err(bad)?;
    Ok(format!("{}.{}", b64(&enc.to_bytes()), b64(&data)))
}

/// A key of 32 bytes that encrypts messages or a file.
#[derive(Clone, PartialEq, Eq)]
pub struct DataKey(Zeroizing<[u8; 32]>);

impl std::fmt::Debug for DataKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DataKey(…)")
    }
}

impl DataKey {
    pub fn generate() -> Self {
        Self(Zeroizing::new(random()))
    }

    pub fn from_slice(bytes: &[u8]) -> Res<Self> {
        let bytes: [u8; 32] = bytes
            .try_into()
            .map_err(|_| ChatError::invalid("a key has 32 bytes"))?;
        Ok(Self(Zeroizing::new(bytes)))
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_slice()
    }

    /// Says which key it is without saying the key.
    pub fn mark(&self) -> String {
        hash(&[b"chat/key-mark/v1", self.as_bytes()])
    }

    /// `(nonce, data)`; `context` must be the same to open.
    pub fn encrypt(&self, context: &str, plain: &[u8]) -> Res<([u8; 12], Vec<u8>)> {
        use aes_gcm::aead::{Aead, KeyInit, Payload};
        let nonce: [u8; 12] = random();
        let data = aes_gcm::Aes256Gcm::new_from_slice(self.as_bytes())
            .expect("32 bytes")
            .encrypt(
                aes_gcm::Nonce::from_slice(&nonce),
                Payload {
                    msg: plain,
                    aad: context.as_bytes(),
                },
            )
            .map_err(|_| ChatError::invalid("could not encrypt"))?;
        Ok((nonce, data))
    }

    pub fn decrypt(&self, context: &str, nonce: &[u8], data: &[u8]) -> Res<Vec<u8>> {
        use aes_gcm::aead::{Aead, KeyInit, Payload};
        if nonce.len() != 12 {
            return Err(ChatError::invalid("a nonce has 12 bytes"));
        }
        aes_gcm::Aes256Gcm::new_from_slice(self.as_bytes())
            .expect("32 bytes")
            .decrypt(
                aes_gcm::Nonce::from_slice(nonce),
                Payload {
                    msg: data,
                    aad: context.as_bytes(),
                },
            )
            .map_err(|_| ChatError::untrusted("the content does not open with this key"))
    }
}
