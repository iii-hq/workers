//! `slack::users::*` — directory lookups.

use std::sync::Arc;

use iii_sdk::IIIClient;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::deps::Deps;
use crate::slack_method;

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
pub struct ListReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(flatten, default)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct InfoReq {
    pub user: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct LookupByEmailReq {
    pub email: String,
}

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
pub struct ProfileGetReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
}

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
pub struct ConversationsReq {
    /// Comma-separated types: `public_channel,private_channel,mpim,im`
    /// (default `public_channel`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub types: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclude_archived: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Whose conversations to list; default the token's own user (with a user
    /// token, the person; with a bot token, the bot).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(flatten, default)]
    pub extra: Map<String, Value>,
}

slack_method!(
    conversations,
    "slack::users::conversations",
    "users.conversations",
    "List the conversations a user is a member of (the token's own user by default).",
    ConversationsReq,
    needs_human: false
);
slack_method!(
    list,
    "slack::users::list",
    "users.list",
    "List workspace users.",
    ListReq,
    needs_human: false
);
slack_method!(
    info,
    "slack::users::info",
    "users.info",
    "Get a Slack user's account details: name, timezone, team, and admin/bot flags.",
    InfoReq,
    needs_human: false
);
slack_method!(
    lookup_by_email,
    "slack::users::lookup-by-email",
    "users.lookupByEmail",
    "Look up a Slack workspace user by their email address.",
    LookupByEmailReq,
    needs_human: false
);
slack_method!(
    profile_get,
    "slack::users::profile-get",
    "users.profile.get",
    "Get a user's profile fields: display name, title, phone, and status.",
    ProfileGetReq,
    needs_human: false
);

pub fn register(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    list(iii, deps);
    conversations(iii, deps);
    info(iii, deps);
    lookup_by_email(iii, deps);
    profile_get(iii, deps);
}
