//! The API tokens, which the `secrets` worker keeps. Asked for each request, so that a new one counts at once.
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::json;

use crate::error::{Failure, Res, codes};
use crate::secret::Secret;

const TIMEOUT_MS: u64 = 10_000;

#[async_trait::async_trait]
pub trait Vault: Send + Sync {
    /// The value behind `secret://NAME`.
    async fn read(&self, reference: &str) -> Res<Secret>;
}

#[async_trait::async_trait]
impl Vault for IIIClient {
    async fn read(&self, reference: &str) -> Res<Secret> {
        let request = CallRequest {
            timeout_ms: Some(TIMEOUT_MS),
            ..CallRequest::new("secrets::resolve", json!({ "ref": reference }))
        };
        let answer = self.call(request).await.map_err(|error| failure(&error))?;
        // A token pasted with a line break at its end is still the token.
        let token = answer["value"].as_str().map(str::trim);
        match token.filter(|token| !token.is_empty() && token.chars().all(|c| c.is_ascii_graphic()))
        {
            Some(token) => Ok(Secret::new(token)),
            None => Err(Failure::new(
                codes::TOKEN_MISSING,
                "what secrets has for this site's token is no API token: store it again",
            )),
        }
    }
}

/// By its code only: the words are another worker's.
fn failure(error: &Error) -> Failure {
    match error {
        Error::Remote { code, .. } if code == "SECRET_NOT_FOUND" => Failure::new(
            codes::TOKEN_MISSING,
            "secrets doesn't have this site's token: store it under the name in atlassian's settings",
        ),
        Error::Remote { code, .. } if code == "SECRET_FORBIDDEN" => Failure::new(
            codes::TOKEN_MISSING,
            "secrets doesn't give atlassian this site's token: name atlassian as its consumer",
        ),
        _ => Failure::new(
            codes::SECRETS_UNAVAILABLE,
            "the secrets worker didn't answer",
        ),
    }
}
