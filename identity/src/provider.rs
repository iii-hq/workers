//! What stands behind a person: an invite of this engine, or an account that
//! another worker vouches for.
//!
//! A provider registers two functions:
//!
//! - `identity-<provider>::token { audience }` -> [`Token`], on the machine of
//!   a member: a token for one server and nothing else, that expires soon.
//! - `identity-<provider>::verify { token, audience }` -> [`Account`], on the
//!   server: whose token that is. It has to refuse one made for another server
//!   (`audience`) or for somebody the server's owner did not let in.
//!
//! And one more on a member's machine, when it knows where its accounts lead:
//!
//! - `identity-<provider>::servers {}` -> `{ servers: [{ url, name }] }`: the
//!   engines whose door this account opens, so that a team there is found by
//!   itself. None behind an rbac-proxy that asks `identity::authenticate`:
//!   that one puts whoever connects on the team.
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

use crate::config::check_provider;
use crate::team::Account;

/// The provider looked at the token and the answer is no.
pub const REFUSED: &str = "NOT_A_MEMBER";
/// The person of this machine has to sign in with the provider.
pub const SIGN_IN_REQUIRED: &str = "SIGN_IN_REQUIRED";
/// No worker here has accounts.
pub const NO_ACCOUNT: &str = "NO_ACCOUNT";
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
                    "no worker here answers {function_id}; add or start the one that vouches for {provider} accounts"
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

/// The one provider whose worker is on this engine. Who opens a team's link has set nothing, and with one account to
/// come with there is nothing to choose.
pub async fn only_one(iii: &IIIClient) -> Result<String, Error> {
    let list = iii
        .call(CallRequest {
            function_id: "engine::functions::list".into(),
            payload: json!({ "prefix": "identity-", "include_internal": true }),
            action: None,
            timeout_ms: Some(TIMEOUT_MS),
        })
        .await
        .map_err(|_| {
            coded(
                UNAVAILABLE,
                "the engine did not say which accounts are here",
            )
        })?;
    let mut here = providers(&list, &iii.namespace().unwrap_or_default());
    match (here.pop(), here.is_empty()) {
        (Some(provider), true) => Ok(provider),
        (Some(last), false) => Err(Error::Handler(format!(
            "this machine has more than one kind of account ({}, {last}): set `provider` in the identity settings",
            here.join(", ")
        ))),
        (None, _) => Err(coded(
            NO_ACCOUNT,
            "this machine has no account to come with: add the worker of one, such as iii-cloud, or ask for an invite",
        )),
    }
}

fn providers(functions: &Value, here: &str) -> Vec<String> {
    let mut found: Vec<String> = functions["functions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|function| same_namespace(function["namespace"].as_str().unwrap_or(here), here))
        .filter_map(|function| {
            let id = function["function_id"].as_str()?;
            let provider = id.strip_prefix("identity-")?.strip_suffix("::token")?;
            check_provider(provider).ok()?;
            Some(provider.to_string())
        })
        .collect();
    found.sort();
    found.dedup();
    found
}

/// The engine names the default namespace; a worker's own may be left empty.
pub fn same_namespace(one: &str, other: &str) -> bool {
    let named = |namespace: &str| match namespace.trim() {
        "" => "default".to_string(),
        namespace => namespace.to_string(),
    };
    named(one) == named(other)
}

/// An engine that an account opens.
#[derive(Debug, Deserialize)]
pub struct Place {
    pub url: String,
    /// What the provider calls that computer.
    pub name: String,
}

pub async fn servers(iii: &IIIClient, provider: &str) -> Result<Vec<Place>, Error> {
    #[derive(Deserialize)]
    struct Places {
        servers: Vec<Place>,
    }
    let answer: Places = ask(iii, provider, "servers", json!({})).await?;
    Ok(answer.servers)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_provider_is_known_by_the_function_it_registers() {
        let row = |id: &str, namespace: &str| json!({ "function_id": id, "namespace": namespace });
        let list = json!({ "functions": [
            row("identity-iii-cloud::verify", "default"),
            row("identity-iii-cloud::token", "default"),
            row("identity-acme::token", "another"),
            row("identity-invite::token", "default"),
            row("identity-::token", "default"),
            row("identity-old::token::x", "default"),
            row("identity::token", "default"),
        ] });
        assert_eq!(providers(&list, ""), ["iii-cloud"]);
        assert_eq!(providers(&list, "another"), ["acme"]);
        assert!(providers(&json!({}), "").is_empty());
    }
}
