//! Who the Claude Code sign-in belongs to, as Claude Code's own `/status`
//! shows it: the email, the organization and the plan, read from the
//! `oauthAccount` block Claude Code keeps in its config
//! (`${CLAUDE_CONFIG_DIR:-$HOME}/.claude.json`). Display only: no token is
//! read or returned, and nothing is written.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct AuthStatusRequest {}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AuthStatusResponse {
    /// Claude Code holds a claude.ai sign-in (its config names an account).
    pub signed_in: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub organization: Option<String>,
    /// `team`, `enterprise`, `max` or `pro`, as `/status` names the account.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
}

/// `$CLAUDE_CONFIG_DIR/.claude.json`, else `$HOME/.claude.json`.
fn claude_config_path() -> Option<std::path::PathBuf> {
    if let Some(dir) = std::env::var("CLAUDE_CONFIG_DIR")
        .ok()
        .filter(|s| !s.is_empty())
    {
        return Some(std::path::Path::new(&dir).join(".claude.json"));
    }
    std::env::var("HOME")
        .ok()
        .map(|home| std::path::Path::new(&home).join(".claude.json"))
}

fn text(account: &Value, key: &str) -> Option<String> {
    account
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// The plan an `oauthAccount` block names: the organization's kind first
/// (`claude_team` → `team`), then the rate-limit tier (`…_max_5x` → `max`).
fn plan_of(account: &Value) -> Option<String> {
    let org_type = text(account, "organizationType").unwrap_or_default();
    for plan in ["enterprise", "team", "max", "pro"] {
        if org_type.contains(plan) {
            return Some(plan.to_string());
        }
    }
    let tier = text(account, "userRateLimitTier")
        .or_else(|| text(account, "organizationRateLimitTier"))
        .unwrap_or_default();
    ["max", "pro"]
        .into_iter()
        .find(|plan| tier.contains(plan))
        .map(str::to_string)
}

/// The status a Claude Code config file says (`None` when it is missing).
pub fn status_from_config(root: Option<&Value>) -> AuthStatusResponse {
    let Some(account) = root.and_then(|r| r.get("oauthAccount")) else {
        return AuthStatusResponse::default();
    };
    let email = text(account, "emailAddress");
    AuthStatusResponse {
        signed_in: email.is_some() || text(account, "accountUuid").is_some(),
        email,
        organization: text(account, "organizationName"),
        plan: plan_of(account),
    }
}

/// Read the local Claude Code config now.
pub fn read_status() -> AuthStatusResponse {
    let root = claude_config_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|contents| serde_json::from_str::<Value>(&contents).ok());
    status_from_config(root.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_email_organization_and_team_plan() {
        let root = json!({ "oauthAccount": {
            "emailAddress": "me@example.com",
            "organizationName": "iii",
            "organizationType": "claude_team",
            "userRateLimitTier": "default_claude_max_5x",
            "accountUuid": "u-1"
        }});
        assert_eq!(
            status_from_config(Some(&root)),
            AuthStatusResponse {
                signed_in: true,
                email: Some("me@example.com".into()),
                organization: Some("iii".into()),
                plan: Some("team".into()),
            }
        );
    }

    #[test]
    fn falls_back_to_the_rate_limit_tier() {
        let root = json!({ "oauthAccount": {
            "emailAddress": "me@example.com",
            "userRateLimitTier": "default_claude_max_20x"
        }});
        assert_eq!(status_from_config(Some(&root)).plan.as_deref(), Some("max"));
    }

    #[test]
    fn no_config_or_account_is_signed_out() {
        assert_eq!(status_from_config(None), AuthStatusResponse::default());
        assert!(!status_from_config(Some(&json!({}))).signed_in);
    }
}
