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

use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::Value;

use crate::deps::Deps;

const API_BASE: &str = "https://slack.com/api";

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

/// Call a Slack method with the configured **bot** token.
pub async fn call(deps: &Deps, method: &str, params: Value) -> Result<Value, Error> {
    let cfg = deps.cfg().await;
    if cfg.bot_token.trim().is_empty() {
        return Err(Error::Handler("slack: bot_token is not configured".into()));
    }
    call_with_token(deps, method, params, &cfg.bot_token, cfg.timeout_ms).await
}

/// Call a Slack method with the configured **user** token (`xoxp-`). Used by
/// methods that bot tokens cannot perform (e.g. `search.messages`).
pub async fn call_user(deps: &Deps, method: &str, params: Value) -> Result<Value, Error> {
    let cfg = deps.cfg().await;
    let Some(token) = cfg.user_token.as_deref().filter(|t| !t.trim().is_empty()) else {
        return Err(Error::Handler(format!(
            "slack {method}: requires a user_token (xoxp-) in configuration"
        )));
    };
    call_with_token(deps, method, params, token, cfg.timeout_ms).await
}

pub async fn call_with_token(
    deps: &Deps,
    method: &str,
    params: Value,
    token: &str,
    timeout_ms: u64,
) -> Result<Value, Error> {
    let url = format!("{API_BASE}/{method}");
    let req = deps
        .http
        .post(&url)
        .bearer_auth(token)
        .timeout(Duration::from_millis(timeout_ms.max(1000)));
    let req = if requires_form_encoding(method) {
        req.header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded; charset=utf-8",
        )
        .body(encode_form_params(&params))
    } else {
        let body = serde_json::to_vec(&params)
            .map_err(|e| Error::Handler(format!("slack serialize {method}: {e}")))?;
        req.header(
            reqwest::header::CONTENT_TYPE,
            "application/json; charset=utf-8",
        )
        .body(body)
    };
    let resp = req
        .send()
        .await
        .map_err(|e| Error::Handler(format!("slack http {method}: {}", e.without_url())))?;
    let payload: Value = resp
        .json()
        .await
        .map_err(|e| Error::Handler(format!("slack json {method}: {e}")))?;
    if payload.get("ok").and_then(Value::as_bool) != Some(true) {
        let err = payload
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("unknown_error");
        return Err(Error::Handler(format!("slack {method} failed: {err}")));
    }
    Ok(payload)
}

/// Run `auth.test` and return the parsed identity.
pub async fn auth_test(deps: &Deps) -> Result<crate::deps::Identity, Error> {
    let v = call(deps, "auth.test", serde_json::json!({})).await?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    Ok(crate::deps::Identity {
        team: s("team"),
        team_id: s("team_id"),
        user_id: s("user_id"),
        bot_id: s("bot_id"),
        url: s("url"),
        enterprise_id: s("enterprise_id"),
    })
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
}
