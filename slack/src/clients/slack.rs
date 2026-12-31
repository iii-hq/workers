//! Slack Web API client.
//!
//! Slack's Web API splits methods between:
//! - JSON-accepting write/POST endpoints (`chat.*`, `views.*`, `assistant.*`,
//!   `reactions.add`, `conversations.create`, `files.completeUploadExternal`, …)
//!   that accept `application/json; charset=utf-8`, and
//! - GET / form-encoded read endpoints (`conversations.list`,
//!   `conversations.info`, `conversations.history`, `conversations.replies`,
//!   `conversations.members`, `users.*`, `files.info`, `files.list`,
//!   `files.getUploadURLExternal`, `reactions.get`, `pins.list`,
//!   `chat.getPermalink`, `search.*`, …) where Slack **ignores or rejects**
//!   JSON bodies and requires `application/x-www-form-urlencoded`.
//!
//! We send form-encoded bodies for form-only methods (and any request whose
//! params are flat scalar values when the method is a known form endpoint),
//! and `application/json; charset=utf-8` for JSON endpoints (which also
//! avoids Slack's `missing_charset` warning).
//!
//! Tokens are read from the live configuration on every call; a `secret://NAME`
//! token is resolved through the secrets worker at that moment, so a rotated
//! secret is used on the next call without a restart. No error carries a token.

use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::Value;

use crate::deps::Deps;

/// Methods in Slack's Web API that do **not** accept `application/json` bodies
/// and require `application/x-www-form-urlencoded` (or query params on GET).
/// Sending JSON to these either fails with `invalid_arguments` (e.g.
/// `conversations.info`, `conversations.history`, `users.info`) or silently
/// drops parameters like `types=private_channel` (e.g. `conversations.list`).
fn requires_form_encoding(method: &str) -> bool {
    matches!(
        method,
        "conversations.list"
            | "conversations.info"
            | "conversations.history"
            | "conversations.replies"
            | "conversations.members"
            | "users.list"
            | "users.info"
            | "users.lookupByEmail"
            | "users.profile.get"
            | "users.conversations"
            | "files.info"
            | "files.list"
            | "files.getUploadURLExternal"
            | "reactions.get"
            | "reactions.list"
            | "pins.list"
            | "bookmarks.list"
            | "chat.getPermalink"
            | "search.messages"
            | "search.files"
            | "search.all"
            | "team.info"
            | "bots.info"
            | "emoji.list"
            | "usergroups.list"
            | "usergroups.users.list"
    )
}

/// Encode a JSON object of Slack API parameters into an
/// `application/x-www-form-urlencoded` body. `null` fields are omitted;
/// strings, numbers, and booleans are formatted as scalars; nested objects or
/// arrays are JSON-encoded as their form field value.
fn encode_form_params(params: &Value) -> String {
    let Some(map) = params.as_object() else {
        return String::new();
    };
    let mut pairs = Vec::with_capacity(map.len());
    for (k, v) in map {
        let encoded_val = match v {
            Value::Null => continue,
            Value::String(s) => s.clone(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => n.to_string(),
            other => other.to_string(),
        };
        pairs.push(format!(
            "{}={}",
            urlencoding::encode(k),
            urlencoding::encode(&encoded_val)
        ));
    }
    pairs.join("&")
}

/// Which configured token a call sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Bot,
    User,
}

impl TokenKind {
    /// The configuration field holding this token.
    pub fn field(self) -> &'static str {
        match self {
            Self::Bot => "bot_token",
            Self::User => "user_token",
        }
    }
}

/// The token a typed call sends: the user token when the caller asks to act as
/// the user or when no bot token is configured, else the bot token.
pub fn choose(has_bot: bool, use_user_token: bool) -> TokenKind {
    if use_user_token || !has_bot {
        TokenKind::User
    } else {
        TokenKind::Bot
    }
}

/// How a typed call is sent: in which workspace (`None` is the default one) and
/// whether as the user.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Route {
    pub workspace: Option<String>,
    pub use_user_token: bool,
}

/// What one call needs: the resolved token, the API root and the timeout.
pub struct Credentials {
    pub kind: TokenKind,
    pub token: String,
    pub api_base: String,
    pub timeout_ms: u64,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("kind", &self.kind)
            .field("token", &"[REDACTED]")
            .field("api_base", &self.api_base)
            .finish()
    }
}

/// The credentials a typed call uses: `route`'s workspace, as the user when
/// `use_user_token` or when that workspace has no bot token, else as its bot.
pub async fn credentials(deps: &Deps, method: &str, route: &Route) -> Result<Credentials, Error> {
    let cfg = deps.cfg().await;
    let ws = cfg
        .workspace(route.workspace.as_deref())
        .map_err(|e| Error::Handler(format!("slack {method}: {e}")))?;
    let kind = choose(ws.has_bot(), route.use_user_token);
    credentials_of(deps, method, &cfg, route.workspace.as_deref(), kind).await
}

async fn credentials_of(
    deps: &Deps,
    method: &str,
    cfg: &crate::config::WorkerConfig,
    workspace: Option<&str>,
    kind: TokenKind,
) -> Result<Credentials, Error> {
    let ws = cfg
        .workspace(workspace)
        .map_err(|e| Error::Handler(format!("slack {method}: {e}")))?;
    let (field, configured) = match kind {
        TokenKind::Bot => (ws.field("bot_token"), ws.bot_token),
        TokenKind::User => (ws.field("user_token"), ws.user_token),
    };
    let token = deps
        .secret(&field, configured)
        .await
        .map_err(|reason| Error::Handler(format!("slack {method}: {reason}")))?;
    let Some(token) = token else {
        return Err(Error::Handler(match kind {
            TokenKind::Bot => format!("slack {method}: {field} is not configured"),
            TokenKind::User => {
                format!("slack {method}: requires a {field} (xoxp-) in configuration")
            }
        }));
    };
    let api_base = ws.api_base().map_err(Error::Handler)?;
    Ok(Credentials {
        kind,
        token,
        api_base,
        timeout_ms: cfg.timeout_ms,
    })
}

/// Call a Slack method with credentials resolved before, so the steps of one
/// operation (an upload's reservation and completion) use the same token and
/// API root even when the configuration changes in between.
pub async fn call_with(
    deps: &Deps,
    creds: &Credentials,
    method: &str,
    params: Value,
) -> Result<Value, Error> {
    call_with_token(
        deps,
        &creds.api_base,
        method,
        params,
        &creds.token,
        creds.timeout_ms,
    )
    .await
}

/// [`call_with`], with what became of a call that has no good answer.
pub async fn ask_with(
    deps: &Deps,
    creds: &Credentials,
    method: &str,
    params: Value,
) -> Result<Value, Failed> {
    let (base, token) = (&creds.api_base, &creds.token);
    post(deps, base, method, params, token, creds.timeout_ms).await
}

/// [`ask_with`] for something that others see: when Slack's answer to it is
/// lost, the error says that it may have happened, and is no invitation to do it
/// again.
pub async fn send_with(
    deps: &Deps,
    creds: &Credentials,
    method: &str,
    params: Value,
) -> Result<Value, Failed> {
    let sent = ask_with(deps, creds, method, params).await;
    sent.map_err(|failed| match failed {
        Failed::Unknown(why) => Failed::Unknown(format!(
            "slack {method} outcome_unknown: nobody knows whether Slack did it, because its answer didn't come ({why}). Don't call this again before you looked: read the conversation with slack::conversations::history, or its thread with slack::conversations::replies."
        )),
        failed => failed,
    })
}

/// Call a Slack method for a typed function, sent as [`credentials`] chooses.
pub async fn call_routed(
    deps: &Deps,
    method: &str,
    params: Value,
    route: &Route,
) -> Result<Value, Error> {
    let c = credentials(deps, method, route).await?;
    call_with_token(deps, &c.api_base, method, params, &c.token, c.timeout_ms).await
}

/// Call a Slack method with the default workspace's **bot** token (the bridge's
/// calls).
pub async fn call(deps: &Deps, method: &str, params: Value) -> Result<Value, Error> {
    call_kind(deps, None, TokenKind::Bot, method, params).await
}

/// Call a Slack method with a workspace's **user** token (`xoxp-`). Used by
/// methods that bot tokens cannot perform (e.g. `search.messages`).
pub async fn call_user(
    deps: &Deps,
    workspace: Option<&str>,
    method: &str,
    params: Value,
) -> Result<Value, Error> {
    call_kind(deps, workspace, TokenKind::User, method, params).await
}

async fn call_kind(
    deps: &Deps,
    workspace: Option<&str>,
    kind: TokenKind,
    method: &str,
    params: Value,
) -> Result<Value, Error> {
    let cfg = deps.cfg().await;
    let c = credentials_of(deps, method, &cfg, workspace, kind).await?;
    call_with_token(deps, &c.api_base, method, params, &c.token, c.timeout_ms).await
}

/// The POST of one Web API call: Bearer token, and the arguments form-encoded for
/// the methods Slack reads only that way ([`requires_form_encoding`]), as JSON
/// for the rest.
pub fn request(
    http: &reqwest::Client,
    url: &str,
    method: &str,
    params: &Value,
    token: &str,
    timeout_ms: u64,
) -> Result<reqwest::RequestBuilder, Error> {
    let req = http
        .post(url)
        .bearer_auth(token)
        .timeout(Duration::from_millis(timeout_ms.max(1000)));
    Ok(if requires_form_encoding(method) {
        req.header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(encode_form_params(params))
    } else {
        let body = serde_json::to_vec(params)
            .map_err(|e| Error::Handler(format!("slack serialize {method}: {e}")))?;
        req.header(
            reqwest::header::CONTENT_TYPE,
            "application/json; charset=utf-8",
        )
        .body(body)
    })
}

pub async fn call_with_token(
    deps: &Deps,
    api_base: &str,
    method: &str,
    params: Value,
    token: &str,
    timeout_ms: u64,
) -> Result<Value, Error> {
    let answer = post(deps, api_base, method, params, token, timeout_ms).await;
    answer.map_err(Error::from)
}

/// Why a call has no good answer.
#[derive(Debug)]
pub enum Failed {
    /// It didn't happen: Slack said so, or never got it.
    Not(String),
    /// It didn't happen: Slack takes no more requests for so long.
    Limited { wait: Duration, why: String },
    /// Slack may have done it all the same.
    Unknown(String),
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Not(why) | Self::Limited { why, .. } | Self::Unknown(why)) = self;
        f.write_str(why)
    }
}

/// How long to wait when Slack doesn't say it.
const A_WHILE: Duration = Duration::from_secs(30);

impl From<Failed> for Error {
    fn from(failed: Failed) -> Self {
        Error::Handler(failed.to_string())
    }
}

/// Slack's own errors after which some of it may have happened.
const MAYBE_DONE: [&str; 3] = ["fatal_error", "internal_error", "service_unavailable"];

async fn post(
    deps: &Deps,
    api_base: &str,
    method: &str,
    params: Value,
    token: &str,
    timeout_ms: u64,
) -> Result<Value, Failed> {
    let url = format!("{api_base}/{method}");
    let sent = request(&deps.http, &url, method, &params, token, timeout_ms)
        .map_err(|error| Failed::Not(error.to_string()))?
        .send()
        .await;
    let resp = sent.map_err(|e| {
        let is_unsent = e.is_connect() || e.is_builder();
        let why = format!("slack http {method}: {}", e.without_url());
        match is_unsent {
            true => Failed::Not(why),
            false => Failed::Unknown(why),
        }
    })?;
    let status = resp.status();
    let wait = resp.headers().get(reqwest::header::RETRY_AFTER);
    let wait = wait.and_then(|wait| wait.to_str().ok()?.trim().parse().ok());
    let wait = wait.map_or(A_WHILE, Duration::from_secs);
    let payload: Value = resp.json().await.map_err(|e| match status {
        status if status.is_success() => {
            Failed::Unknown(format!("slack json {method}: {}", e.without_url()))
        }
        status => {
            let why = format!("slack {method} failed: HTTP {}", status.as_u16());
            match status.is_server_error() {
                _ if status == reqwest::StatusCode::TOO_MANY_REQUESTS => {
                    Failed::Limited { wait, why }
                }
                true => Failed::Unknown(why),
                false => Failed::Not(why),
            }
        }
    })?;
    if payload.get("ok").and_then(Value::as_bool) != Some(true) {
        let err = payload
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("unknown_error");
        let why = format!("slack {method} failed: {err}");
        return Err(match MAYBE_DONE.contains(&err) {
            _ if err == "ratelimited" => Failed::Limited { wait, why },
            true => Failed::Unknown(why),
            false => Failed::Not(why),
        });
    }
    // Slack's own failures say ok: false (a 429 too); an answer that is not a
    // success yet says ok: true is no success.
    if !status.is_success() {
        return Err(Failed::Unknown(format!(
            "slack {method} failed: HTTP {}",
            status.as_u16()
        )));
    }
    Ok(payload)
}

/// Run `auth.test` with the default workspace's bot token.
pub async fn auth_test(deps: &Deps) -> Result<crate::deps::Identity, Error> {
    auth_test_with(deps, None, TokenKind::Bot).await
}

/// Run `auth.test` with one token of one workspace and return the identity.
pub async fn auth_test_with(
    deps: &Deps,
    workspace: Option<&str>,
    kind: TokenKind,
) -> Result<crate::deps::Identity, Error> {
    let v = call_kind(deps, workspace, kind, "auth.test", serde_json::json!({})).await?;
    Ok(identity(&v))
}

/// [`auth_test_with`] against a given configuration rather than the live one,
/// so a status reports the tokens of the configuration it lists.
pub async fn auth_test_in(
    deps: &Deps,
    cfg: &crate::config::WorkerConfig,
    workspace: Option<&str>,
    kind: TokenKind,
) -> Result<crate::deps::Identity, Error> {
    let c = credentials_of(deps, "auth.test", cfg, workspace, kind).await?;
    let v = call_with_token(
        deps,
        &c.api_base,
        "auth.test",
        serde_json::json!({}),
        &c.token,
        c.timeout_ms,
    )
    .await?;
    Ok(identity(&v))
}

/// The identity fields of an `auth.test` payload.
pub fn identity(v: &Value) -> crate::deps::Identity {
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    crate::deps::Identity {
        team: s("team"),
        team_id: s("team_id"),
        user_id: s("user_id"),
        bot_id: s("bot_id"),
        url: s("url"),
        enterprise_id: s("enterprise_id"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn form_encoding_covers_slack_read_and_upload_reserve_methods() {
        for m in [
            "conversations.list",
            "conversations.info",
            "conversations.history",
            "conversations.replies",
            "conversations.members",
            "users.info",
            "users.list",
            "users.lookupByEmail",
            "users.profile.get",
            "users.conversations",
            "files.getUploadURLExternal",
            "reactions.get",
            "pins.list",
            "chat.getPermalink",
            "search.messages",
        ] {
            assert!(
                requires_form_encoding(m),
                "expected {m} to require form encoding"
            );
        }
        for m in [
            "chat.postMessage",
            "chat.update",
            "reactions.add",
            "conversations.create",
            "views.open",
            "files.completeUploadExternal",
            "auth.test",
        ] {
            assert!(
                !requires_form_encoding(m),
                "expected {m} to stay JSON-encoded"
            );
        }
    }

    #[test]
    fn encode_form_params_formats_scalars_and_skips_nulls() {
        let body = encode_form_params(&json!({
            "types": "public_channel,private_channel",
            "exclude_archived": true,
            "limit": 200,
            "cursor": null,
        }));
        let mut parts: Vec<&str> = body.split('&').collect();
        parts.sort();
        assert_eq!(
            parts,
            vec![
                "exclude_archived=true",
                "limit=200",
                "types=public_channel%2Cprivate_channel",
            ]
        );
    }

    #[test]
    fn the_user_token_is_chosen_when_asked_or_when_there_is_no_bot() {
        assert_eq!(choose(true, false), TokenKind::Bot);
        assert_eq!(choose(true, true), TokenKind::User);
        assert_eq!(choose(false, false), TokenKind::User);
        assert_eq!(choose(false, true), TokenKind::User);
    }
}
