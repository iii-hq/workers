//! `slack::auth::test` and `slack::config-status` (identity + health badge).

use std::sync::Arc;

use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::clients::slack;
use crate::deps::{Deps, Identity};

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct AuthTestReq {}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ConfigStatusReq {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigStatus {
    /// True when the configured bot_token authenticates against Slack.
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot_user_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enterprise_id: Option<String>,
    /// Whether the inbound bridge is enabled (socket or http transport configured).
    pub bridge_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// One actionable reason per configured `secret://` token field that does not
    /// resolve (names the field and the secret, never a value).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secret_errors: Vec<String>,
}

/// Resolve every configured token field and collect the reasons the ones that
/// are `secret://` references fail.
async fn secret_errors(deps: &Deps) -> Vec<String> {
    let cfg = deps.cfg().await;
    let fields = [
        ("bot_token", Some(cfg.bot_token.as_str())),
        ("user_token", cfg.user_token.as_deref()),
        ("app_token", cfg.app_token.as_deref()),
        ("signing_secret", cfg.signing_secret.as_deref()),
    ];
    let mut errors = Vec::new();
    for (field, value) in fields {
        if let Err(reason) = deps.secret(field, value).await {
            errors.push(reason);
        }
    }
    errors
}

pub async fn config_status(deps: &Deps) -> Result<ConfigStatus, Error> {
    let bridge_enabled = deps.cfg().await.bridge_enabled();
    let secret_errors = secret_errors(deps).await;
    match slack::auth_test(deps).await {
        Ok(id) => {
            *deps.identity.write().await = Some(id.clone());
            let Identity {
                team,
                team_id,
                user_id,
                bot_id,
                url,
                enterprise_id,
            } = id;
            Ok(ConfigStatus {
                ok: true,
                team,
                team_id,
                bot_user_id: user_id,
                bot_id,
                url,
                enterprise_id,
                bridge_enabled,
                error: None,
                secret_errors,
            })
        }
        Err(e) => {
            // Auth failed — drop any stale cached identity.
            *deps.identity.write().await = None;
            Ok(ConfigStatus {
                ok: false,
                team: None,
                team_id: None,
                bot_user_id: None,
                bot_id: None,
                url: None,
                enterprise_id: None,
                bridge_enabled,
                error: Some(e.to_string()),
                secret_errors,
            })
        }
    }
}

pub fn register(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    super::register(
        iii,
        deps,
        "slack::auth::test",
        "Check the bot token and return the bot/workspace identity (auth.test).",
        |d, _req: AuthTestReq| async move {
            let value = crate::clients::slack::call(&d, "auth.test", serde_json::json!({})).await?;
            Ok(crate::response::SlackResponse::from_value(value))
        },
    );
    super::register(
        iii,
        deps,
        "slack::config-status",
        "Validate the configured Slack credentials and report identity + health (for the console badge).",
        |d, _req: ConfigStatusReq| async move { config_status(&d).await },
    );
}
