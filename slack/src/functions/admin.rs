//! `slack::auth::test` and `slack::config-status` (identity + health badge).

use std::sync::Arc;

use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::clients::slack::{self, TokenKind};
use crate::deps::{Deps, Identity};
use crate::functions::Routed;

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct AuthTestReq {}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ConfigStatusReq {}

/// What `auth.test` says about one configured token.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct TokenStatus {
    /// True when the token authenticates against Slack.
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team_id: Option<String>,
    /// The bot user (bot token) or the person (user token) the token acts as.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enterprise_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl TokenStatus {
    fn from_result(result: &Result<Identity, Error>) -> Self {
        match result {
            Ok(id) => Self {
                ok: true,
                team: id.team.clone(),
                team_id: id.team_id.clone(),
                user_id: id.user_id.clone(),
                bot_id: id.bot_id.clone(),
                url: id.url.clone(),
                enterprise_id: id.enterprise_id.clone(),
                error: None,
            },
            Err(e) => Self {
                ok: false,
                error: Some(e.to_string()),
                ..Self::default()
            },
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigStatus {
    /// True when every configured Slack token (bot and user) authenticates.
    pub ok: bool,
    /// Bot identity (from the bot token), kept for existing consumers.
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
    /// The token fields that are set (`bot_token`, `user_token`, `app_token`,
    /// `signing_secret`); never their values.
    pub configured_tokens: Vec<String>,
    /// `auth.test` of the bot token, when one is configured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot: Option<TokenStatus>,
    /// `auth.test` of the user token, when one is configured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<TokenStatus>,
    /// Whether the inbound bridge is enabled (socket or http transport configured).
    pub bridge_enabled: bool,
    /// Why a configured bridge transport stays off (no bot token).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bridge_disabled_reason: Option<String>,
    /// The first failure among the configured tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// One actionable reason per configured `secret://` token field that does not
    /// resolve (names the field and the secret, never a value).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secret_errors: Vec<String>,
}

/// Resolve every configured token field: the names of those that are set, and
/// the reasons the `secret://` ones that fail do.
async fn token_fields(deps: &Deps) -> (Vec<String>, Vec<String>) {
    let cfg = deps.cfg().await;
    let fields = [
        ("bot_token", Some(cfg.bot_token.as_str())),
        ("user_token", cfg.user_token.as_deref()),
        ("app_token", cfg.app_token.as_deref()),
        ("signing_secret", cfg.signing_secret.as_deref()),
    ];
    let mut configured = Vec::new();
    let mut errors = Vec::new();
    for (field, value) in fields {
        if value.is_some_and(|v| !v.trim().is_empty()) {
            configured.push(field.to_string());
        }
        if let Err(reason) = deps.secret(field, value).await {
            errors.push(reason);
        }
    }
    (configured, errors)
}

pub async fn config_status(deps: &Deps) -> Result<ConfigStatus, Error> {
    let cfg = deps.cfg().await;
    let (configured_tokens, secret_errors) = token_fields(deps).await;

    let bot = if cfg.has_bot() {
        let result = slack::auth_test_with(deps, TokenKind::Bot).await;
        // The cached identity is the bot's; drop it when the bot token fails.
        *deps.identity.write().await = result.as_ref().ok().cloned();
        Some(TokenStatus::from_result(&result))
    } else {
        *deps.identity.write().await = None;
        None
    };
    let user = if cfg.has_user() {
        let result = slack::auth_test_with(deps, TokenKind::User).await;
        Some(TokenStatus::from_result(&result))
    } else {
        None
    };

    let statuses = [bot.as_ref(), user.as_ref()];
    let ok = statuses.iter().flatten().all(|s| s.ok) && statuses.iter().any(Option::is_some);
    let error = statuses.iter().flatten().find_map(|s| s.error.clone());
    let legacy = bot.as_ref().filter(|b| b.ok);
    Ok(ConfigStatus {
        ok,
        team: legacy.and_then(|b| b.team.clone()),
        team_id: legacy.and_then(|b| b.team_id.clone()),
        bot_user_id: legacy.and_then(|b| b.user_id.clone()),
        bot_id: legacy.and_then(|b| b.bot_id.clone()),
        url: legacy.and_then(|b| b.url.clone()),
        enterprise_id: legacy.and_then(|b| b.enterprise_id.clone()),
        configured_tokens,
        bot,
        user,
        bridge_enabled: cfg.bridge_enabled(),
        bridge_disabled_reason: cfg.bridge_blocked().map(str::to_string),
        error,
        secret_errors,
    })
}

pub fn register(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    super::register(
        iii,
        deps,
        "slack::auth::test",
        "Check a token and return the identity it acts as (auth.test): the bot's, or the user's with use_user_token.",
        |d, req: Routed<AuthTestReq>| async move {
            let value =
                slack::call_as(&d, "auth.test", serde_json::json!({}), req.use_user_token).await?;
            Ok(crate::response::SlackResponse::from_value(value))
        },
    );
    super::register(
        iii,
        deps,
        "slack::config-status",
        "Validate the configured Slack credentials and report which tokens are set, the identity of each, and health (for the console badge).",
        |d, _req: ConfigStatusReq| async move { config_status(&d).await },
    );
}
