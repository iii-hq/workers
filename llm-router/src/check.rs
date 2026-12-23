//! `router::provider::check`: what a provider's key may do, one line per
//! permission. A provider answers it on `provider::<id>::check {spend?}`; one
//! without that function is `supported: false`, which says nothing about its
//! key. The key's reference is read again first, so a key somebody just
//! replaced is the one that is checked.

use std::sync::Arc;

use futures::future::BoxFuture;
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::config::state::{ConfigCell, snapshot};
use crate::registry::resolve::referenced_secrets;
use crate::registry::store::RegistryStore;
use crate::secrets::{Refetch, SecretCache};
use crate::types::errors::{RouterCode, RouterError, is_function_not_found};

/// A provider asks its service several things, some twice.
const CHECK_TIMEOUT_MS: u64 = 25_000;

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ProviderCheckRequest {
    /// Provider id.
    pub provider: String,
    /// Settle what a free request cannot, with the smallest real one: it uses
    /// the account (each `proof` says how much). Off when omitted.
    #[serde(default)]
    pub spend: Option<bool>,
}

/// `provider::<id>::check`'s request.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct CheckRequest {
    /// Settle what a free request cannot, with the smallest real one.
    #[serde(default)]
    pub spend: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    Yes,
    No,
    /// Nobody could tell; `says` says why.
    Unknown,
}

/// One thing a key may or may not do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Check {
    /// `signs_in`, `reads_aloud`, `writes_speech`, `lists_voices`,
    /// `shows_credits`, or one of the provider's own.
    pub id: String,
    /// What a person calls it.
    pub name: String,
    pub state: CheckState,
    /// One sentence: what it means, or what stops working.
    pub says: String,
    /// On `no`: how to give the key that permission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
    /// On `unknown`: what `spend: true` would use to settle it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof: Option<String>,
}

/// What is left of the account's credits, in the service's own unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Credits {
    pub left: u64,
    pub limit: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<i64>,
}

/// A short sound the account paid for, to be heard instead of paid again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Sample {
    pub audio_base64: String,
    /// `audio/mpeg`, `audio/wav`.
    pub mime: String,
}

/// `provider::<id>::check`'s answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CheckReply {
    #[serde(default)]
    pub checks: Vec<Check>,
    /// Absent when the key may not show them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<Credits>,
    /// The page of the service where keys are edited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manage_url: Option<String>,
    /// With `spend: true`: what the key read aloud to prove it may.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample: Option<Sample>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderCheckResponse {
    pub provider: String,
    /// `false`: this provider has no check, and `checks` is empty.
    pub supported: bool,
    #[serde(flatten)]
    pub reply: CheckReply,
}

/// The caller's answer from what the provider's function gave.
fn response_of(
    provider: String,
    outcome: Result<serde_json::Value, Error>,
) -> Result<ProviderCheckResponse, Error> {
    let (supported, reply) = match outcome {
        Ok(reply) => {
            let mut reply: CheckReply = serde_json::from_value(reply).map_err(|_| {
                RouterError::new(
                    RouterCode::BadProviderResponse,
                    format!("provider::{provider}::check did not return a checks array."),
                )
            })?;
            reply.manage_url = reply.manage_url.filter(|url| url.starts_with("https://"));
            (true, reply)
        }
        Err(e) if is_function_not_found(&e) => (false, CheckReply::default()),
        Err(Error::Timeout) => {
            return Err(RouterError::new(
                RouterCode::ProviderUnavailable,
                format!("Provider {provider} did not answer provider::{provider}::check."),
            )
            .into());
        }
        Err(e) => {
            return Err(crate::voices::provider_failure(
                &provider,
                "check its key",
                &e,
            ));
        }
    };
    Ok(ProviderCheckResponse {
        provider,
        supported,
        reply,
    })
}

pub fn make_provider_check(
    iii: IIIClient,
    config: ConfigCell,
    registry: Arc<RegistryStore>,
    secrets: Arc<SecretCache>,
) -> impl Fn(ProviderCheckRequest) -> BoxFuture<'static, Result<ProviderCheckResponse, Error>>
+ Send
+ Sync
+ 'static {
    move |req: ProviderCheckRequest| {
        let (iii, config, registry, secrets) = (
            iii.clone(),
            config.clone(),
            registry.clone(),
            secrets.clone(),
        );
        Box::pin(async move {
            let provider = req.provider.trim().to_string();
            if registry.get(&provider).await.is_none() {
                return Err(RouterError::new(
                    RouterCode::UnknownProvider,
                    format!("Provider \"{provider}\" is not registered."),
                )
                .into());
            }
            let own: Vec<String> = referenced_secrets(&snapshot(&config))
                .into_iter()
                .filter(|(_, users)| users.contains(&provider))
                .map(|(reference, _)| reference)
                .collect();
            secrets.refresh(own, Refetch::KeepLastGood).await;
            let outcome = iii
                .call(CallRequest {
                    function_id: format!("provider::{provider}::check"),
                    payload: json!({ "spend": req.spend.unwrap_or(false) }),
                    action: None,
                    timeout_ms: Some(CHECK_TIMEOUT_MS),
                })
                .await;
            response_of(provider, outcome)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(code: &str, message: &str) -> Error {
        Error::Remote {
            code: code.into(),
            message: message.into(),
            stacktrace: None,
        }
    }

    #[test]
    fn the_providers_lines_reach_the_caller_as_they_are() {
        let reply = json!({
            "checks": [
                { "id": "signs_in", "name": "Signs in", "state": "yes", "says": "Known." },
                { "id": "writes_speech", "name": "Writes", "state": "no", "says": "Not allowed.", "how": "Allow it." }
            ],
            "credits": { "left": 3, "limit": 10 },
            "manage_url": "https://example.com/keys"
        });
        let response = response_of("acme".into(), Ok(reply)).unwrap();
        assert_eq!(
            serde_json::to_value(&response).unwrap(),
            json!({
                "provider": "acme", "supported": true,
                "checks": [
                    { "id": "signs_in", "name": "Signs in", "state": "yes", "says": "Known." },
                    { "id": "writes_speech", "name": "Writes", "state": "no", "says": "Not allowed.", "how": "Allow it." }
                ],
                "credits": { "left": 3, "limit": 10 },
                "manage_url": "https://example.com/keys"
            })
        );
        let in_clear = json!({ "checks": [], "manage_url": "http://example.com" });
        let response = response_of("acme".into(), Ok(in_clear)).unwrap();
        assert_eq!(response.reply.manage_url, None);
    }

    #[test]
    fn a_provider_without_a_check_is_not_an_error() {
        let response = response_of(
            "acme".into(),
            Err(remote("function_not_found", "no such function")),
        )
        .unwrap();
        assert!(!response.supported && response.reply.checks.is_empty());
    }

    #[test]
    fn a_failure_keeps_its_code_and_leaves_the_words_behind() {
        let error = response_of(
            "acme".into(),
            Err(remote(
                "invocation_failed",
                "handler error: provider/not_configured: secret-tail",
            )),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("provider/not_configured"), "{error}");
        assert!(!error.contains("secret-tail"), "{error}");
        let odd = response_of("acme".into(), Ok(json!({ "checks": "none" }))).unwrap_err();
        assert!(odd.to_string().contains("router/bad_provider_response"));
        let late = response_of("acme".into(), Err(Error::Timeout)).unwrap_err();
        assert!(late.to_string().contains("router/provider_unavailable"));
    }
}
