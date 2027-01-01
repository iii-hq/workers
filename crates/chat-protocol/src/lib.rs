//! What `chat-server` and `chat-client` agree on.
//!
//! - [`keys`]: a machine's two keys (one signs, one receives sealed keys) and
//!   the recovery key, which is a machine made of a code on paper.
//! - [`chain`]: a person's machines as a chain of signed links. Every link is
//!   signed by a machine the chain already holds, so nobody else, the server
//!   included, can add a machine to a person.
//! - [`conversation`]: the operations that make a conversation (who is in it,
//!   its name) and the key of a private one, sealed to each member.
//! - [`entry`]: what a conversation is made of, one signed line after another.
//! - [`parts`]: what a message carries besides its words, and those words for
//!   who can not draw it.
//! - [`api`]: the server's door, its requests and its answers.
//! - [`people`]: what a person says of themselves, and who is active.
//! - [`codes`]: the codes people read to each other.
//!
//! What a machine signs travels as the exact string it signed, next to the
//! signature. Nobody writes it again to check it.

pub mod api;
pub mod chain;
pub mod codes;
pub mod conversation;
pub mod entry;
pub mod keys;
pub mod parts;
pub mod people;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The version of the format. A server and a client with another number do not talk.
pub const PROTOCOL: u32 = 1;

/// The last moment that programs and calendars agree on: the end of the year 9999, in milliseconds.
pub const MAX_TIME: i64 = 253_402_300_799_999;

/// Whether a time that somebody else says can be shown as one.
pub fn is_moment(at: i64) -> bool {
    (0..=MAX_TIME).contains(&at)
}

/// Why something was refused: a code for programs and a sentence for people.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatError {
    pub code: String,
    pub message: String,
}

impl ChatError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    /// A signature, a key or a sealed part that does not check.
    pub fn untrusted(message: impl Into<String>) -> Self {
        Self::new("UNTRUSTED", message)
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("INVALID", message)
    }
}

impl std::fmt::Display for ChatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for ChatError {}

pub type Res<T> = Result<T, ChatError>;

/// A text and the signature of a machine over that exact text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Signed {
    /// The JSON that was signed, as text.
    pub payload: String,
    /// Ed25519 over the domain and the payload, base64url.
    pub signature: String,
}

impl Signed {
    /// Signs `body` for one use: a signature of one `domain` is nothing in another.
    pub fn make<T: Serialize>(keys: &keys::MachineKeys, domain: &str, body: &T) -> Res<Self> {
        let payload = serde_json::to_string(body).map_err(|e| ChatError::invalid(e.to_string()))?;
        let signature = keys.sign(domain, payload.as_bytes());
        Ok(Self { payload, signature })
    }

    /// The body, not checked. Call [`Signed::check`] with the key it names.
    pub fn read<T: DeserializeOwned>(&self) -> Res<T> {
        serde_json::from_str(&self.payload)
            .map_err(|e| ChatError::invalid(format!("the signed text is not readable: {e}")))
    }

    pub fn check(&self, domain: &str, sign_key: &str) -> Res<()> {
        keys::verify(domain, self.payload.as_bytes(), &self.signature, sign_key)
    }
}

/// A uuid in its one form: small letters, with dashes. An id names a file and a row, on disks and in databases that do not
/// agree on which spellings are the same.
pub fn check_id(id: &str) -> Res<()> {
    let ok = id.len() == 36
        && id.bytes().enumerate().all(|(at, b)| match at {
            8 | 13 | 18 | 23 => b == b'-',
            _ => matches!(b, b'0'..=b'9' | b'a'..=b'f'),
        });
    if ok {
        Ok(())
    } else {
        Err(ChatError::invalid("an id is a uuid in small letters"))
    }
}

pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn unb64(text: &str) -> Res<Vec<u8>> {
    URL_SAFE_NO_PAD
        .decode(text)
        .map_err(|_| ChatError::invalid("not base64url"))
}

pub fn unb64_32(text: &str) -> Res<[u8; 32]> {
    unb64(text)?
        .try_into()
        .map_err(|_| ChatError::invalid("a key has 32 bytes"))
}

/// SHA-256 of the parts, each preceded by its length, in base64url.
pub fn hash(parts: &[&[u8]]) -> String {
    let mut sha = Sha256::new();
    for part in parts {
        sha.update((part.len() as u64).to_be_bytes());
        sha.update(part);
    }
    b64(&sha.finalize())
}

pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).expect("the system gives random bytes");
    bytes
}
