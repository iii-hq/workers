//! The `identity` configuration entry.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const CONFIG_ID: &str = "identity";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct IdentityConfig {
    /// Folder of `team.json` (who is on the team of this engine) and `servers.json` (the teams this machine joined).
    /// Relative paths resolve from the Compose project directory.
    pub data_path: String,
    /// Where people of this team may also come from, besides invites: the accounts that a worker of this engine
    /// vouches for as `identity-<provider>::verify`, such as `iii-cloud`. Empty: invites only. This machine joins the
    /// teams of others with the same account; when empty, with the only one whose worker is here.
    pub provider: String,
    /// Where people with an invite come in, when an invite is to be a link to click: the `https://` address of an
    /// rbac-proxy in front of this engine that shows a browser `identity::invite-page` (its `page_function_id`), or
    /// `tunnel:<target>`, the target of this engine's tunnel worker that leads to such a proxy, which this worker then
    /// keeps open. Empty: invites carry the team's address and are pasted.
    pub invite_door: String,
    /// What a member may call through an rbac-proxy that asks `identity::authenticate`: the doors of the workers that
    /// serve the team, each of which asks `identity::verify` who comes in. Function ids; `*` after `<worker>::` is any
    /// characters. A member may also observe what is here, unless its worker registered it with `observable: false`.
    pub member_functions: Vec<String>,
    /// The workers of this engine that get this machine's token of a team it joined.
    pub token_consumers: Vec<String>,
}

impl Default for IdentityConfig {
    fn default() -> Self {
        let of = |names: &[&str]| names.iter().map(|name| (*name).to_string()).collect();
        Self {
            data_path: iii_worker_paths::default_path("data/identity"),
            provider: String::new(),
            invite_door: String::new(),
            member_functions: of(&[
                "kanban::team::hello",
                "kanban::team::call",
                "chat-server::team::hello",
                "chat-server::team::call",
            ]),
            token_consumers: of(&["kanban", "chat-client"]),
        }
    }
}

/// `identity-<provider>` is a worker name.
pub fn check_provider(provider: &str) -> Result<(), String> {
    let fits = (1..=64).contains(&provider.len())
        && provider
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if fits && provider != crate::team::INVITE {
        Ok(())
    } else {
        Err(format!(
            "a provider is the end of a worker's name (identity-<provider>), lowercase letters, digits and hyphens: {provider:?}"
        ))
    }
}

impl IdentityConfig {
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let mut config: Self =
            serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
        config.provider = config.provider.trim().to_string();
        if !config.provider.is_empty() {
            check_provider(&config.provider)?;
        }
        config.invite_door = config.invite_door.trim().trim_end_matches('/').to_string();
        crate::door::Door::of(&config.invite_door)?;
        if config.data_path.trim().is_empty() {
            config.data_path = Self::default().data_path;
        }
        for pattern in &config.member_functions {
            check_pattern(pattern)?;
        }
        Ok(config)
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("the configuration serializes")
    }

    pub fn file(&self, name: &str) -> PathBuf {
        iii_worker_paths::resolve_path(&self.data_path).join(name)
    }
}

/// `<worker>::…`, with the worker written out. rbac-proxy takes more (`*::team::*`, `match("…")`), which can be wide
/// enough to hand every member the team itself, or the engine, without looking like it.
fn check_pattern(pattern: &str) -> Result<(), String> {
    let (worker, function) = pattern.split_once("::").unwrap_or_default();
    let word = |text: &str, more: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c) || more.contains(c))
    };
    if !word(worker, "") || !word(function, ":.*") {
        return Err(format!(
            "member_functions: {pattern:?} is not the id of a worker's function, or <worker>::* with the worker written out"
        ));
    }
    if ["identity", "engine", "configuration"].contains(&worker) || worker.starts_with("identity-")
    {
        return Err(format!(
            "member_functions: {pattern} would hand every member what is this engine's own"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_is_left_out_is_the_default() {
        let config = IdentityConfig::from_json(&json!({ "provider": " iii-cloud " })).unwrap();
        assert_eq!(config.provider, "iii-cloud");
        assert_eq!(config.data_path, IdentityConfig::default().data_path);
        let default = IdentityConfig::default();
        assert_eq!(IdentityConfig::from_json(&default.to_json()), Ok(default));
        let door = json!({ "invite_door": " https://team.example.com/ " });
        let door = IdentityConfig::from_json(&door).unwrap().invite_door;
        assert_eq!(door, "https://team.example.com");
        let wide = json!({ "member_functions": ["kanban::team::*", "my_board::hello"] });
        assert!(IdentityConfig::from_json(&wide).is_ok());
    }

    #[test]
    fn a_setting_that_cannot_work_is_refused() {
        for wrong in [
            json!({ "provider": "III Cloud" }),
            json!({ "provider": "invite" }),
            json!({ "member_functions": ["*"] }),
            json!({ "member_functions": ["identity::*"] }),
            json!({ "member_functions": ["identity::team::get"] }),
            json!({ "member_functions": ["identity-iii-cloud::token"] }),
            json!({ "member_functions": ["configuration::set"] }),
            json!({ "member_functions": ["*::team::*"] }),
            json!({ "member_functions": ["kanban::team::call", "match(\"*\")"] }),
            json!({ "member_functions": ["match(\"kanban::*\")"] }),
            json!({ "member_functions": ["k*::team::hello"] }),
            json!({ "member_functions": ["kanban::"] }),
            json!({ "members": [] }),
            json!({ "invite_door": "wss://team.example.com" }),
            json!({ "invite_door": "https://team.example.com/?x=1" }),
            json!({ "invite_door": "tunnel:" }),
            json!({ "invite_door": "tunnel:Team One" }),
        ] {
            assert!(IdentityConfig::from_json(&wrong).is_err(), "{wrong}");
        }
    }
}
