//! `provider::github-copilot::auth::status`: who is signed in, for the ADE's
//! connection details. Reads the GitHub user and the Copilot plan with the
//! credential the worker already uses; never returns a token.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

use crate::auth::{GithubCredential, resolve_credential};
use crate::request::client_headers;

pub const USER_URL: &str = "https://api.github.com/user";
pub const COPILOT_USER_URL: &str = "https://api.github.com/copilot_internal/user";
/// Each GitHub lookup's budget. Both run at once, well inside the ADE's
/// 8 s deadline for the whole call (credential resolution and the reply
/// need their share), and one that stalls leaves the other's answer.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct AuthStatusRequest {}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AuthStatusResponse {
    /// A credential is present. Whether GitHub still accepts it shows on the next call.
    pub signed_in: bool,
    /// GitHub username.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
    /// The account's public email, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// Copilot plan as GitHub names it (`individual`, `business`, `free`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// The fields of `GET /user` and `GET copilot_internal/user` the status keeps.
pub fn status_from(user: Option<&Value>, copilot: Option<&Value>) -> AuthStatusResponse {
    AuthStatusResponse {
        signed_in: true,
        login: user
            .and_then(|u| text(u, "login"))
            .or_else(|| copilot.and_then(|c| text(c, "login"))),
        email: user.and_then(|u| text(u, "email")),
        plan: copilot
            .and_then(|c| text(c, "copilot_plan"))
            .or_else(|| copilot.and_then(|c| text(c, "access_type_sku"))),
    }
}

async fn get_json(http: &reqwest::Client, url: &str, oauth: &str) -> Option<Value> {
    let mut req = http
        .get(url)
        .timeout(LOOKUP_TIMEOUT)
        .header("authorization", format!("token {oauth}"))
        .header("accept", "application/json");
    for (name, value) in client_headers() {
        req = req.header(name, value);
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.json::<Value>().await.ok()
}

pub async fn read_status(iii: &iii_sdk::IIIClient, http: &reqwest::Client) -> AuthStatusResponse {
    match resolve_credential(iii).await {
        None => AuthStatusResponse::default(),
        // A ready Copilot bearer is not a GitHub token: nothing to look up.
        Some(GithubCredential::Bearer(_)) => AuthStatusResponse {
            signed_in: true,
            ..Default::default()
        },
        Some(GithubCredential::Oauth(oauth)) => {
            let (user, copilot) = tokio::join!(
                get_json(http, USER_URL, &oauth),
                get_json(http, COPILOT_USER_URL, &oauth)
            );
            status_from(user.as_ref(), copilot.as_ref())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_login_email_and_plan() {
        let user = json!({ "login": "octo", "email": "octo@example.com", "id": 1 });
        let copilot = json!({ "copilot_plan": "individual", "login": "octo" });
        let status = status_from(Some(&user), Some(&copilot));
        assert_eq!(status.login.as_deref(), Some("octo"));
        assert_eq!(status.email.as_deref(), Some("octo@example.com"));
        assert_eq!(status.plan.as_deref(), Some("individual"));
        assert!(status.signed_in);
    }

    #[test]
    fn a_failed_lookup_still_reads_signed_in() {
        let status = status_from(None, None);
        assert!(status.signed_in);
        assert_eq!(status.login, None);
    }

    #[test]
    fn a_private_email_is_left_out() {
        let user = json!({ "login": "octo", "email": null });
        let status = status_from(Some(&user), None);
        assert_eq!(status.email, None);
        assert_eq!(status.login.as_deref(), Some("octo"));
    }

    #[test]
    fn never_serializes_unknown_fields() {
        let out = serde_json::to_value(AuthStatusResponse::default()).unwrap();
        assert_eq!(out, json!({ "signed_in": false }));
    }
}
