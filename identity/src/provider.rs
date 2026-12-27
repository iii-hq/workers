//! What stands behind a person: an invite of this engine, or an account that
//! an `identity-<provider>` worker vouches for.
//!
//! A provider registers two functions:
//!
//! - `identity-<provider>::token { audience }` -> [`Token`], on the machine of
//!   a member: a token for one server and nothing else, that expires soon.
//! - `identity-<provider>::verify { token, audience }` -> [`Account`], on the
//!   server: whose token that is. It has to refuse one made for another server
//!   (`audience`) or for somebody the server's owner did not let in.
//!
//! `audience` is the `host[:port]` the members reach the server at. A refusal
//! is [`REFUSED`] or [`SIGN_IN_REQUIRED`]; any other error means that nobody
//! can say now.

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::team::Account;

/// The provider looked at the token and the answer is no.
pub const REFUSED: &str = "NOT_A_MEMBER";
/// The person of this machine has to sign in with the provider.
pub const SIGN_IN_REQUIRED: &str = "SIGN_IN_REQUIRED";
/// Nobody can say now; the same call may work later.
pub const UNAVAILABLE: &str = "IDENTITY_UNAVAILABLE";

const TIMEOUT_MS: u64 = 15_000;

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub struct Token {
    /// For the `Authorization: Bearer` of the connection, and for the hello of the worker on the other side.
    pub token: String,
    /// When to ask for another; null: it holds until this machine is removed.
    #[serde(default)]
    pub expires_at: Option<String>,
}

pub fn coded(code: &str, message: impl Into<String>) -> Error {
    Error::Remote {
        code: code.to_string(),
        message: message.into(),
        stacktrace: None,
    }
}

async fn ask<T: DeserializeOwned>(
    iii: &IIIClient,
    provider: &str,
    function: &str,
    payload: Value,
) -> Result<T, Error> {
    let function_id = format!("identity-{provider}::{function}");
    let answer = iii
        .call(CallRequest {
            function_id: function_id.clone(),
            payload,
            action: None,
            timeout_ms: Some(TIMEOUT_MS),
        })
        .await
        .map_err(|error| match error {
            Error::Remote { code, message, .. }
                if code == REFUSED || code == SIGN_IN_REQUIRED =>
            {
                coded(&code, message)
            }
            Error::Remote { code, .. } if code.eq_ignore_ascii_case("function_not_found") => coded(
                UNAVAILABLE,
                format!(
                    "the worker identity-{provider} is not running here; add it (`iii call compose::add worker=identity-{provider}`) or start it"
                ),
            ),
            // Its message could quote what it was asked.
            Error::Remote { code, .. } => {
                coded(UNAVAILABLE, format!("{function_id} failed ({code})"))
            }
            _ => coded(UNAVAILABLE, format!("{function_id} did not answer")),
        })?;
    serde_json::from_value(answer)
        .map_err(|_| coded(UNAVAILABLE, format!("{function_id} gave an unknown answer")))
}

pub async fn token(iii: &IIIClient, provider: &str, audience: &str) -> Result<Token, Error> {
    ask(iii, provider, "token", json!({ "audience": audience })).await
}

pub async fn verify(
    iii: &IIIClient,
    provider: &str,
    token: &str,
    audience: &str,
) -> Result<Account, Error> {
    let payload = json!({ "token": token, "audience": audience });
    ask(iii, provider, "verify", payload).await
}
