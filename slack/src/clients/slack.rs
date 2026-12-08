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

/// Call a Slack method for a typed function: as the user when `use_user_token`, else as
/// the bot, or as the user when there is no bot token (see [`choose`]).
pub async fn call_as(
    deps: &Deps,
    method: &str,
    params: Value,
    use_user_token: bool,
) -> Result<Value, Error> {
    let cfg = deps.cfg().await;
    call_with(
        deps,
        &cfg,
        choose(cfg.has_bot(), use_user_token),
        method,
        params,
    )
    .await
}

/// Call a Slack method with the configured **bot** token (the bridge's calls).
pub async fn call(deps: &Deps, method: &str, params: Value) -> Result<Value, Error> {
    let cfg = deps.cfg().await;
    call_with(deps, &cfg, TokenKind::Bot, method, params).await
}

/// Call a Slack method with the configured **user** token (`xoxp-`). Used by
/// methods that bot tokens cannot perform (e.g. `search.messages`).
pub async fn call_user(deps: &Deps, method: &str, params: Value) -> Result<Value, Error> {
    let cfg = deps.cfg().await;
    call_with(deps, &cfg, TokenKind::User, method, params).await
}

async fn call_with(
    deps: &Deps,
    cfg: &crate::config::WorkerConfig,
    kind: TokenKind,
    method: &str,
    params: Value,
) -> Result<Value, Error> {
    let configured = match kind {
        TokenKind::Bot => Some(cfg.bot_token.as_str()),
        TokenKind::User => cfg.user_token.as_deref(),
    };
    let Some(token) = token(deps, method, kind.field(), configured).await? else {
        return Err(Error::Handler(match kind {
            TokenKind::Bot => format!("slack {method}: bot_token is not configured"),
            TokenKind::User => {
                format!("slack {method}: requires a user_token (xoxp-) in configuration")
            }
        }));
    };
    let base = cfg.api_base().map_err(Error::Handler)?;
    call_with_token(deps, &base, method, params, &token, cfg.timeout_ms).await
}

/// The token `field` stands for, resolved now; `None` when it is unset.
async fn token(
    deps: &Deps,
    method: &str,
    field: &str,
    configured: Option<&str>,
) -> Result<Option<String>, Error> {
    deps.secret(field, configured)
        .await
        .map_err(|reason| Error::Handler(format!("slack {method}: {reason}")))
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
    let url = format!("{api_base}/{method}");
    let resp = request(&deps.http, &url, method, &params, token, timeout_ms)?
        .send()
        .await
        .map_err(|e| Error::Handler(format!("slack http {method}: {}", e.without_url())))?;
    let payload: Value = resp
        .json()
        .await
        .map_err(|e| Error::Handler(format!("slack json {method}: {}", e.without_url())))?;
    if payload.get("ok").and_then(Value::as_bool) != Some(true) {
        let err = payload
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("unknown_error");
        return Err(Error::Handler(format!("slack {method} failed: {err}")));
    }
    Ok(payload)
}

/// Run `auth.test` with the bot token and return the parsed identity.
pub async fn auth_test(deps: &Deps) -> Result<crate::deps::Identity, Error> {
    auth_test_with(deps, TokenKind::Bot).await
}

/// Run `auth.test` with one configured token and return the parsed identity.
pub async fn auth_test_with(deps: &Deps, kind: TokenKind) -> Result<crate::deps::Identity, Error> {
    let cfg = deps.cfg().await;
    let v = call_with(deps, &cfg, kind, "auth.test", serde_json::json!({})).await?;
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
