//! `slack::auth::test` and `slack::config-status` (identity + health badge).

use std::sync::Arc;

use futures_util::future::{join, join_all};
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::clients::slack::{self, TokenKind};
use crate::config::WorkerConfig;
use crate::deps::{Deps, Identity};
use crate::functions::Routed;
use crate::workspaces::Workspace;

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct AuthTestReq {}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ConfigStatusReq {}

/// What `auth.test` says about one configured token.
#[derive(Debug, Default, Clone, Serialize, JsonSchema)]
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
    fn identity(&self) -> Identity {
        Identity {
            team: self.team.clone(),
            team_id: self.team_id.clone(),
            user_id: self.user_id.clone(),
            bot_id: self.bot_id.clone(),
            url: self.url.clone(),
            enterprise_id: self.enterprise_id.clone(),
        }
    }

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
    /// True when every configured Slack token (bot and user, in every workspace)
    /// authenticates.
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
    /// The default workspace's token fields that are set (`bot_token`,
    /// `user_token`), and `app_token` / `signing_secret`; never their values.
    pub configured_tokens: Vec<String>,
    /// `auth.test` of the default workspace's bot token, when one is configured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot: Option<TokenStatus>,
    /// `auth.test` of the default workspace's user token, when one is configured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<TokenStatus>,
    /// Every configured workspace, the default first, with its tokens and the
    /// identity of each.
    pub workspaces: Vec<WorkspaceStatus>,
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
    /// Why observers of `slack::on-message` hear nothing, or not all, of what
    /// they ask for: a conversation or thread that cannot be read, a filter
    /// that names nothing to read where Slack's events do not come or rules out
    /// the workspaces that would be read, a workspace that is not configured, a search that fails for messages for the person
    /// (`input.for_me`) or for what one person writes, or a limit of Slack's
    /// that makes the worker ask less often.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_message_problems: Vec<String>,
}

/// One workspace in [`ConfigStatus`].
#[derive(Debug, Serialize, JsonSchema)]
pub struct WorkspaceStatus {
    /// The name a call passes as `workspace`; `default` for the top-level tokens.
    pub name: String,
    /// True for the workspace calls without `workspace` use (and the bridge).
    pub default: bool,
    /// The token fields this workspace sets (`bot_token`, `user_token`); never
    /// their values.
    pub configured_tokens: Vec<String>,
    /// The Slack Web API root it calls.
    pub api_base_url: String,
    /// `auth.test` of its bot token, when one is configured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot: Option<TokenStatus>,
    /// `auth.test` of its user token, when one is configured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<TokenStatus>,
}

impl WorkspaceStatus {
    fn ok(&self) -> bool {
        [&self.bot, &self.user].into_iter().flatten().all(|s| s.ok)
    }
}

async fn workspace_status(deps: &Deps, cfg: &WorkerConfig, ws: &Workspace<'_>) -> WorkspaceStatus {
    let name = Some(ws.name);
    // The tokens of the configuration this status lists, not of a reload since.
    let check = |set: bool, kind: TokenKind| async move {
        match set {
            true => Some(TokenStatus::from_result(
                &slack::auth_test_in(deps, cfg, name, kind).await,
            )),
            false => None,
        }
    };
    // The bot and user checks run at once.
    let (bot, user) = join(
        check(ws.has_bot(), TokenKind::Bot),
        check(ws.has_user(), TokenKind::User),
    )
    .await;
    let configured_tokens = [("bot_token", ws.has_bot()), ("user_token", ws.has_user())]
        .into_iter()
        .filter(|(_, set)| *set)
        .map(|(field, _)| field.to_string())
        .collect();
    WorkspaceStatus {
        name: ws.name.to_string(),
        default: ws.is_default,
        configured_tokens,
        api_base_url: ws.api_base_url.to_string(),
        bot,
        user,
    }
}

/// The reasons the configured `secret://` token fields that fail do, across
/// the bridge fields and every workspace.
async fn secret_errors(deps: &Deps, cfg: &WorkerConfig) -> Vec<String> {
    let mut fields = vec![
        ("app_token".to_string(), cfg.app_token.as_deref()),
        ("signing_secret".to_string(), cfg.signing_secret.as_deref()),
    ];
    for ws in cfg.all_workspaces() {
        fields.push((ws.field("bot_token"), ws.bot_token));
        fields.push((ws.field("user_token"), ws.user_token));
    }
    join_all(
        fields
            .iter()
            .map(|(field, value)| deps.secret(field, *value)),
    )
    .await
    .into_iter()
    .filter_map(Result::err)
    .collect()
}

pub async fn config_status(deps: &Deps) -> Result<ConfigStatus, Error> {
    let cfg = deps.cfg().await;
    // Every workspace's auth.test checks (and the secret resolutions) run
    // concurrently, so the status takes one round trip, not one per token.
    let all = cfg.all_workspaces();
    let (secret_errors, workspaces) = join(
        secret_errors(deps, &cfg),
        join_all(all.iter().map(|ws| workspace_status(deps, &cfg, ws))),
    )
    .await;
    let default = workspaces
        .iter()
        .find(|w| w.default)
        .expect("the default workspace is always listed");

    // The cached identity is the default bot's: refresh it, or drop it when that
    // token fails. Only under the apply lock, and only while the configuration
    // still names the bot checked here, so a reload's newer identity (stored by
    // `ingress::apply`) is never overwritten with an older bot's.
    {
        let _apply = deps.ingress_apply.lock().await;
        let key = crate::ingress::bot_key(&cfg);
        if crate::ingress::bot_key(&*deps.cfg().await) == key {
            let identity = default
                .bot
                .as_ref()
                .filter(|b| b.ok)
                .map(TokenStatus::identity);
            *deps.identity_bot.lock().await = identity.as_ref().map(|_| key);
            *deps.identity.write().await = identity;
        }
    }

    let mut configured_tokens = default.configured_tokens.clone();
    for (field, value) in [
        ("app_token", cfg.app_token.as_deref()),
        ("signing_secret", cfg.signing_secret.as_deref()),
    ] {
        if value.is_some_and(|v| !v.trim().is_empty()) {
            configured_tokens.push(field.to_string());
        }
    }
    let ok = workspaces.iter().all(WorkspaceStatus::ok);
    let error = workspaces
        .iter()
        .flat_map(|w| [&w.bot, &w.user])
        .flatten()
        .find_map(|s| s.error.clone());
    let legacy = default.bot.as_ref().filter(|b| b.ok);
    Ok(ConfigStatus {
        ok,
        team: legacy.and_then(|b| b.team.clone()),
        team_id: legacy.and_then(|b| b.team_id.clone()),
        bot_user_id: legacy.and_then(|b| b.user_id.clone()),
        bot_id: legacy.and_then(|b| b.bot_id.clone()),
        url: legacy.and_then(|b| b.url.clone()),
        enterprise_id: legacy.and_then(|b| b.enterprise_id.clone()),
        configured_tokens,
        bot: default.bot.clone(),
        user: default.user.clone(),
        workspaces,
        bridge_enabled: cfg.bridge_enabled(),
        bridge_disabled_reason: cfg.bridge_blocked().map(str::to_string),
        error,
        secret_errors,
        on_message_problems: deps.messages.problems(),
    })
}

pub fn register(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    super::register(
        iii,
        deps,
        "slack::auth::test",
        "Check a token and return the identity it acts as (auth.test): the bot's, or the user's with use_user_token, in the default or the named workspace.",
        |d, req: Routed<AuthTestReq>| async move {
            let value =
                slack::call_routed(&d, "auth.test", serde_json::json!({}), &req.route()).await?;
            Ok(crate::response::SlackResponse::from_value(value))
        },
    );
    super::register(
        iii,
        deps,
        "slack::config-status",
        "Validate the configured Slack credentials and report each workspace, which tokens are set, the identity of each, and health (for the console badge).",
        |d, _req: ConfigStatusReq| async move { config_status(&d).await },
    );
}
