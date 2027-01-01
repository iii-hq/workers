//! A source's token, read from the `secrets` worker when it is needed. It is kept
//! in memory only, never in the configuration or an answer.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use iii_quiet_traces::Quiet;
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, Capture, IIIClient, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::service::Devices;
use crate::source::Token;

/// Called after every change of a secret, whoever may read it.
const ON_CHANGED_FN: &str = "secrets::on-changed";
pub const ON_CHANGE_TOLD_FN: &str = "devices::on-secret-change";
/// The name a secret has to list among its `consumers`.
const CONSUMER: &str = "devices";
const RESOLVE_FN: &str = "secrets::resolve";
/// All about a secret but its value.
const ABOUT_FN: &str = "secrets::get";
const TIMEOUT_MS: u64 = 5_000;
const SCHEME: &str = "secret://";

/// Why there is no token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub why: String,
    /// The `secrets` worker said so. Otherwise it only didn't answer, and a
    /// token read before is still good.
    pub for_sure: bool,
}

/// A token, and when it was last stored.
#[derive(Debug, Clone)]
pub struct Secret {
    pub token: Token,
    pub stored: Option<String>,
}

/// Reads the token behind a reference.
pub type Read = Arc<dyn Fn(String) -> BoxFuture<'static, Result<Secret, Missing>> + Send + Sync>;

/// `secret://NAME` as the `secrets` worker reads it, or `None`. A value kept
/// anywhere else than in its vault is no reference for this worker: what this
/// token opens is a shell on somebody's computer.
pub fn reference(text: &str) -> Option<String> {
    let text = text.trim();
    let scheme = text.get(..SCHEME.len())?;
    let name = &text[SCHEME.len()..];
    let fine = scheme.eq_ignore_ascii_case(SCHEME)
        && name.len() <= 128
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    fine.then(|| format!("{SCHEME}{name}"))
}

pub fn from_worker(iii: Arc<IIIClient>) -> Read {
    Arc::new(move |reference| {
        let iii = iii.clone();
        Box::pin(async move {
            let ask = |function: &str, payload: Value| {
                let request = CallRequest {
                    function_id: function.to_string(),
                    payload,
                    action: None,
                    timeout_ms: Some(TIMEOUT_MS),
                };
                iii.call(request.namespace("default"))
            };
            // The time first, then the value.
            let name = reference.trim_start_matches(SCHEME);
            let about = ask(ABOUT_FN, json!({ "name": name })).await;
            let stored = about
                .ok()
                .and_then(|a| Some(a.get("updated_at")?.as_str()?.to_string()));
            let answer = ask(RESOLVE_FN, json!({ "ref": reference })).await;
            let token = read(answer.as_ref(), &reference)?;
            Ok(Secret { token, stored })
        })
    })
}

fn read(answer: Result<&Value, &Error>, reference: &str) -> Result<Token, Missing> {
    let missing = |for_sure, why: String| Missing { why, for_sure };
    let name = reference.trim_start_matches(SCHEME);
    match answer {
        Ok(answer) => match answer["value"].as_str().map(str::trim) {
            Some(value) if !value.is_empty() => Ok(Token::new(value.to_string())),
            _ => Err(missing(true, format!("the secret {name} is empty"))),
        },
        Err(Error::Remote { code, message, .. }) => {
            // A handler can also report its code as plain text.
            let says = |wanted: &str| code == wanted || message.contains(wanted);
            Err(if says("SECRET_NOT_FOUND") {
                missing(
                    true,
                    format!("there is no secret {name}; store the source's token there"),
                )
            } else if says("SECRET_FORBIDDEN") {
                missing(
                    true,
                    format!("{CONSUMER} may not read the secret {name}; add it to its consumers"),
                )
            } else {
                missing(
                    false,
                    format!("the secrets worker can't read the secret {name} now"),
                )
            })
        }
        Err(_) => Err(missing(
            false,
            format!("the secrets worker doesn't answer; it has the source's token ({name})"),
        )),
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
struct Changed {}

/// Read the tokens again when a secret changed. The event names it, but not its
/// value; which one it was makes no difference.
pub fn observe_changes(iii: &IIIClient, devices: Arc<Devices>) {
    iii.register_function(
        ON_CHANGE_TOLD_FN,
        RegisterFunction::new_async(move |Quiet(_): Quiet<Changed>| {
            let devices = devices.clone();
            async move {
                devices.settle_in().await;
                Ok::<_, Error>(json!({ "ok": true }))
            }
        })
        .description("Internal: read the sources' tokens again after a secret changed.")
        .metadata(json!({ "internal": true })),
    );
    iii.observe(
        Source::function(ON_CHANGED_FN).capture([Capture::Output]),
        ON_CHANGE_TOLD_FN,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_vault_is_a_place_for_a_token() {
        assert_eq!(
            reference(" SECRET://DEVICES_POOL_MAC ").as_deref(),
            Some("secret://DEVICES_POOL_MAC")
        );
        for other in [
            "",
            "slk_abc",
            "env://TOKEN",
            "secret://",
            "secret://a b",
            "secret://1",
            "sécret://a",
        ] {
            assert_eq!(reference(other), None, "{other}");
        }
    }

    #[test]
    fn a_missing_token_is_told_by_its_name_alone() {
        let told = |code: &str| {
            let error = Error::Remote {
                code: code.into(),
                message: "value slk_abc".into(),
                stacktrace: None,
            };
            read(Err(&error), "secret://MAC").map(|_| ()).unwrap_err()
        };
        assert!(told("SECRET_NOT_FOUND").for_sure);
        assert!(told("SECRET_FORBIDDEN").why.contains("consumers"));
        assert!(!told("VAULT_ERROR").for_sure);
        for code in ["SECRET_NOT_FOUND", "SECRET_FORBIDDEN", "VAULT_ERROR"] {
            let why = told(code).why;
            assert!(why.contains("MAC") && !why.contains("slk_abc"), "{why}");
        }
        assert!(read(Ok(&json!({ "value": " " })), "secret://MAC").is_err());
        let token = read(Ok(&json!({ "value": "slk_abc" })), "secret://MAC").unwrap();
        assert!(!format!("{token:?}").contains("slk_abc"));
    }
}
