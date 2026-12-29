//! The key of the hashes in [`crate::identity`]: 32 random bytes this worker
//! makes once and keeps as the vault secret `MCP_CLIENT_IDENTITY_KEY`. Without
//! it nobody can try out addresses or commands until a tool's metadata matches.

use ring::hmac::{HMAC_SHA256, Key};
use ring::rand::{SecureRandom, SystemRandom};

use crate::host::{Host, SecretError};

pub const IDENTITY_KEY_SECRET: &str = "MCP_CLIENT_IDENTITY_KEY";
pub const IDENTITY_KEY_REF: &str = "secret://MCP_CLIENT_IDENTITY_KEY";

const BYTES: usize = 32;

/// Read, or made, when the first server connects. The same until a restart.
#[derive(Default)]
pub struct IdentityKey(tokio::sync::Mutex<Option<Key>>);

impl IdentityKey {
    /// `None` when the vault doesn't give it: then nobody can say which server
    /// stands behind a name, until a later connection reads it.
    pub async fn get(&self, host: &dyn Host) -> Option<Key> {
        let mut kept = self.0.lock().await;
        if kept.is_none() {
            match read_or_make(host).await {
                Ok(key) => *kept = Some(key),
                Err(why) => tracing::warn!(
                    "`{IDENTITY_KEY_SECRET}` {why}: this server's tools don't say which server they are of"
                ),
            }
        }
        kept.clone()
    }
}

async fn read_or_make(host: &dyn Host) -> Result<Key, &'static str> {
    // Another mcp-client on the same vault can write its own in between.
    for _ in 0..3 {
        match host.resolve(IDENTITY_KEY_REF).await {
            // One that doesn't read is never written over.
            Ok(text) => return read(&text).ok_or("is not a key"),
            Err(SecretError::NotFound) => {}
            Err(_) => return Err("couldn't be read"),
        }
        let mut bytes = [0u8; BYTES];
        SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| "couldn't be made")?;
        let text: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        if host
            .compare_and_set(IDENTITY_KEY_SECRET, None, &text)
            .await
            .map_err(|_| "couldn't be saved")?
        {
            return Ok(Key::new(HMAC_SHA256, &bytes));
        }
    }
    Err("couldn't be saved")
}

fn read(text: &str) -> Option<Key> {
    if text.len() != 2 * BYTES || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let bytes: Vec<u8> = (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect::<Option<_>>()?;
    Some(Key::new(HMAC_SHA256, &bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_64_hex_characters_are_a_key() {
        assert!(read(&"0f".repeat(BYTES)).is_some());
        for text in ["", "0f", &"0g".repeat(BYTES), &"0f".repeat(BYTES + 1)] {
            assert!(read(text).is_none(), "{text}");
        }
        assert!(read(&"é".repeat(BYTES)).is_none());
    }
}
