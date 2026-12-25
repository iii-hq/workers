//! `push::on-token-dead`: a private event this worker calls after every
//! `unregistered` outcome, so a token store can drop the token without
//! parsing results. It carries the token's SHA-256, never the token.
//!
//! The call is fire-and-forget. A lost one corrects itself: the next send to
//! that token is `unregistered` again and announces it again, and a caller
//! that acts on the outcome itself needs no event at all.

use std::sync::{Arc, Mutex};

use iii_sdk::{CallAction, CallRequest, IIIClient};
use sha2::{Digest, Sha256};

use crate::types::TokenDeadEvent;

pub const TOKEN_DEAD_ID: &str = "push::on-token-dead";

/// Lowercase hex SHA-256 of a token, exactly as it was passed.
pub fn token_sha256(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Where token-dead events go.
pub trait EventSink: Send + Sync {
    fn token_dead(&self, event: TokenDeadEvent);
}

/// Calls `push::on-token-dead` on the bus, fire-and-forget: a send never
/// waits for the event.
pub struct BusSink(Arc<IIIClient>);

impl BusSink {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self(iii)
    }
}

impl EventSink for BusSink {
    fn token_dead(&self, event: TokenDeadEvent) {
        let iii = self.0.clone();
        let payload = match serde_json::to_value(&event) {
            Ok(payload) => payload,
            Err(_) => return,
        };
        tokio::spawn(async move {
            let call = CallRequest {
                function_id: TOKEN_DEAD_ID.to_string(),
                payload,
                action: Some(CallAction::Void),
                timeout_ms: None,
            };
            if let Err(error) = iii.call(call).await {
                tracing::warn!(error = %error, "could not announce a dead token");
            }
        });
    }
}

/// Keeps events in memory (tests).
#[derive(Default)]
pub struct RecordingSink(Mutex<Vec<TokenDeadEvent>>);

impl RecordingSink {
    pub fn events(&self) -> Vec<TokenDeadEvent> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

impl EventSink for RecordingSink {
    fn token_dead(&self, event: TokenDeadEvent) {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).push(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_hash_is_lowercase_hex_sha256() {
        // printf '' | sha256sum
        assert_eq!(
            token_sha256(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(token_sha256("abc").len(), 64);
        assert_ne!(token_sha256("ABC"), token_sha256("abc"), "not normalized");
    }
}
