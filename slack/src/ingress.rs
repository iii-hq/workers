//! Bridge ingress reconciliation. Two inbound transports, picked by config:
//!
//! - **Socket Mode** (`app_token` set): the worker dials out to Slack over a
//!   WebSocket. No public URL needed. Takes precedence.
//! - **HTTP / Events API** (`signing_secret` + `public_base_url`): observe
//!   `http::on-request` with the `POST /slack/events` and
//!   `POST /slack/interactions` routes. The http worker calls the target with
//!   each request, and the target streams the response.
//!
//! Driven at boot and on every config reload.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::{IIIClient, ObserverHandle, Source};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::catch_up;
use crate::clients::socket;
use crate::config::{EVENTS_API_PATH, INTERACTIONS_API_PATH, WorkerConfig};
use crate::deps::Deps;
use crate::functions::{events::EVENTS_ID, interactions::INTERACTIONS_ID};

/// The http worker's request function; each observer serves one route.
pub const ON_REQUEST_FN: &str = "http::on-request";

/// How long a new route observer may stay `pending` before it is reported.
const ROUTE_READY_WAIT: Duration = Duration::from_secs(10);

/// Reconcile both inbound transports to the current config, and refresh the
/// cached Slack identity (the bot user id the bridge needs for mention handling).
/// Applies are serialized, and each does all three from the configuration as it
/// is once `auth.test` has answered, so an older apply can neither undo a newer
/// one's transports (say, a reload adding an `app_token` during boot) nor store
/// its identity over a newer one's.
pub async fn apply(deps: &Arc<Deps>) {
    let _apply = deps.ingress_apply.lock().await;
    refresh_identity(deps).await;
    let cfg = deps.cfg().await;
    reconcile_socket(deps, SocketIdentity::of(&cfg)).await;
    reconcile_http(deps, cfg.http_bridge_enabled()).await;
    // A socket reads what it missed on each connection.
    if !cfg.socket_enabled() {
        catch_up::look(deps);
    }
}

/// Which bot an identity is for: the default workspace's name, its API root and
/// a fingerprint of its configured bot token (the literal or its reference).
pub fn bot_key(cfg: &WorkerConfig) -> [u8; 32] {
    let ws = cfg.default_ws();
    let root = api_root_key(&ws);
    let mut hash = Sha256::new();
    for part in [
        ws.name,
        root.as_str(),
        ws.bot_token.unwrap_or_default().trim(),
    ] {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    hash.finalize().into()
}

/// The API root as the HTTP clients reach it (validated and canonical), so two
/// spellings of one root are one key; a root that does not validate keys as
/// written, and a different accepted root still changes the key.
fn api_root_key(ws: &crate::workspaces::Workspace<'_>) -> String {
    ws.api_base()
        .unwrap_or_else(|_| ws.api_base_url.trim().trim_end_matches('/').to_string())
}

/// Refresh the bot identity with `auth.test`. A failure keeps the cached identity
/// only while it is still the same bot's (a transient error must not blind
/// mention and self detection); when the default workspace or its bot token
/// changed, the old bot's identity is cleared instead of being applied to the new
/// workspace's events.
async fn refresh_identity(deps: &Arc<Deps>) {
    let cfg = deps.cfg().await;
    if !cfg.has_bot() {
        // The bridge acts as the bot: with only a user token it stays off.
        *deps.identity.write().await = None;
        *deps.identity_bot.lock().await = None;
        if let Some(reason) = cfg.bridge_blocked() {
            tracing::warn!(reason, "slack bridge stays off");
        }
        return;
    }
    let key = bot_key(&cfg);
    // The same snapshot as the key: a reload between them cannot check one bot
    // and store it as another.
    let checked = crate::clients::slack::auth_test_in(
        deps,
        &cfg,
        None,
        crate::clients::slack::TokenKind::Bot,
    )
    .await;
    match checked {
        // Stored only while the configuration still names the bot the call was
        // made for: a reload during the call queues its own apply, which checks
        // the new bot, and the old bot's identity must not meet its events meanwhile.
        Ok(id) if bot_key(&*deps.cfg().await) == key => {
            *deps.identity.write().await = Some(id);
            *deps.identity_bot.lock().await = Some(key);
        }
        Ok(_) => {
            *deps.identity.write().await = None;
            *deps.identity_bot.lock().await = None;
            tracing::info!("the default bot changed during auth.test; its result was discarded");
        }
        Err(e) => {
            // Kept only while it is still the configured bot's: a reload to another
            // bot during the failed call must not leave this one's id in place.
            let still = bot_key(&*deps.cfg().await) == key;
            let mut bot = deps.identity_bot.lock().await;
            if still && *bot == Some(key) {
                tracing::warn!(error = %e, "failed to refresh Slack identity (keeping cached)");
            } else {
                *deps.identity.write().await = None;
                *bot = None;
                tracing::warn!(error = %e, "failed to read the new bot's Slack identity; cleared the previous one");
            }
        }
    }
}

/// What a Socket Mode connection is for: the default workspace it serves, the
/// app token it was opened with (a fingerprint of the configured value, which
/// may be a literal token or a `secret://` / `env://` reference) and the API
/// root it opened it through. A connection whose identity is no longer the
/// configured one would deliver another workspace's events.
#[derive(Clone, PartialEq, Eq)]
pub struct SocketIdentity {
    workspace: String,
    app_token: [u8; 32],
    api_base_url: String,
}

impl SocketIdentity {
    /// The identity the configuration asks for; `None` when Socket Mode is off.
    pub fn of(cfg: &WorkerConfig) -> Option<Self> {
        if !cfg.socket_enabled() {
            return None;
        }
        let ws = cfg.default_ws();
        let app_token = cfg.app_token.as_deref().unwrap_or_default().trim();
        Some(Self {
            workspace: ws.name.to_string(),
            app_token: Sha256::digest(app_token.as_bytes()).into(),
            api_base_url: api_root_key(&ws),
        })
    }
}

/// Never prints the app token, not even its fingerprint.
impl std::fmt::Debug for SocketIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SocketIdentity")
            .field("workspace", &self.workspace)
            .field("api_base_url", &self.api_base_url)
            .finish_non_exhaustive()
    }
}

/// The running Socket Mode loop and what it is connected for.
pub struct RunningSocket {
    pub identity: SocketIdentity,
    cancel: CancellationToken,
}

impl RunningSocket {
    fn start(deps: &Arc<Deps>, identity: SocketIdentity) -> Self {
        let cancel = CancellationToken::new();
        let child = cancel.clone();
        let deps = deps.clone();
        let wanted = identity.clone();
        tokio::spawn(async move { socket::run(deps, child, wanted).await });
        Self { identity, cancel }
    }

    /// Closes the connection now (a close frame, then the socket), without
    /// waiting for Slack to disconnect it.
    fn stop(self) {
        self.cancel.cancel();
    }
}

/// Make the running Socket Mode connection match `wanted`: start it, leave it
/// when its identity is unchanged, replace it at once when the default
/// workspace, the app token or the API root changed, stop it when disabled.
/// Runs under the apply lock.
async fn reconcile_socket(deps: &Arc<Deps>, wanted: Option<SocketIdentity>) {
    let mut guard = deps.socket.lock().await;
    let unchanged = match (&wanted, guard.as_ref()) {
        (Some(wanted), Some(running)) => running.identity == *wanted,
        (None, None) => true,
        _ => false,
    };
    if unchanged {
        return;
    }
    let was_running = guard.is_some();
    if let Some(running) = guard.take() {
        running.stop();
    }
    match wanted {
        Some(identity) => {
            if was_running {
                tracing::info!(
                    workspace = %identity.workspace,
                    "socket mode reconnecting: the default workspace, app token or API root changed"
                );
            } else {
                tracing::info!(workspace = %identity.workspace, "socket mode enabled (no public URL required)");
            }
            *guard = Some(RunningSocket::start(deps, identity));
        }
        None => tracing::info!("socket mode disabled"),
    }
}

async fn reconcile_http(deps: &Arc<Deps>, enabled: bool) {
    let mut guard = deps.bridge_routes.lock().await;
    if enabled && guard.is_empty() {
        for (id, path) in [
            (EVENTS_ID, EVENTS_API_PATH),
            (INTERACTIONS_ID, INTERACTIONS_API_PATH),
        ] {
            let route = observe_route(&deps.iii, id, path);
            report_route(route.clone(), id, path);
            guard.push(route);
        }
        if let Some(url) = deps.cfg().await.events_url() {
            tracing::info!(events_url = %url, "http bridge enabled — point Slack Event Subscriptions here");
        }
    } else if !enabled && !guard.is_empty() {
        dispose_routes(guard.drain(..)).await;
        tracing::info!("http bridge disabled — routes removed");
    }
}

/// Stop both transports on shutdown.
pub async fn shutdown(deps: &Arc<Deps>) {
    if let Some(running) = deps.socket.lock().await.take() {
        running.stop();
    }
    let mut guard = deps.bridge_routes.lock().await;
    dispose_routes(guard.drain(..)).await;
}

/// The args of the `http::on-request` observer that serves `POST /<api_path>`.
pub fn route_args(api_path: &str) -> Value {
    json!({ "method": "POST", "path": format!("/{api_path}") })
}

fn observe_route(iii: &IIIClient, function_id: &str, api_path: &str) -> ObserverHandle {
    iii.observe(
        Source::function(ON_REQUEST_FN).args(route_args(api_path)),
        function_id,
    )
}

/// Logs once whether the route became active. The observer stays `pending`
/// while the http worker is absent and serves the route once it registers;
/// it ends in `error` when the http worker refuses it (`HTTP_ROUTE_CONFLICT`).
fn report_route(route: ObserverHandle, function_id: &'static str, api_path: &'static str) {
    tokio::spawn(async move {
        match tokio::time::timeout(ROUTE_READY_WAIT, route.ready()).await {
            Ok(Ok(())) => {
                tracing::info!(function_id, api_path, "bridge route registered")
            }
            Ok(Err(e)) => {
                tracing::error!(error = %e, function_id, api_path, "bridge route refused")
            }
            Err(_) => tracing::warn!(
                function_id,
                api_path,
                "bridge route pending (is the http worker running?)"
            ),
        }
    });
}

async fn dispose_routes(routes: impl Iterator<Item = ObserverHandle>) {
    for route in routes {
        if let Err(e) = route.dispose().await {
            tracing::warn!(error = %e, observer_id = route.id(), "bridge route dispose failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_socket_identity_follows_workspace_app_token_and_api_root() {
        let base = WorkerConfig {
            bot_token: "xoxb-a".into(),
            app_token: Some("xapp-a".into()),
            ..WorkerConfig::default()
        };
        let id = |cfg: &WorkerConfig| SocketIdentity::of(cfg);
        assert!(id(&base).is_some());
        assert_eq!(id(&base), id(&base.clone()));
        let other_token = WorkerConfig {
            app_token: Some("xapp-b".into()),
            ..base.clone()
        };
        assert_ne!(id(&base), id(&other_token));
        let other_root = WorkerConfig {
            api_base_url: "https://slack-gov.com/api".into(),
            ..base.clone()
        };
        assert_ne!(id(&base), id(&other_root));
        let off = WorkerConfig {
            app_token: None,
            ..base.clone()
        };
        assert_eq!(id(&off), None);
        let shown = format!("{:?}", id(&base).unwrap());
        assert!(!shown.contains("xapp"), "{shown}");
    }

    #[test]
    fn routes_are_posts_under_the_slack_prefix() {
        assert_eq!(
            route_args(EVENTS_API_PATH),
            json!({ "method": "POST", "path": "/slack/events" })
        );
        assert_eq!(
            route_args(INTERACTIONS_API_PATH),
            json!({ "method": "POST", "path": "/slack/interactions" })
        );
    }
}
