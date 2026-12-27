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
    /// vouches for as `identity-<provider>::verify`, such as `iii-cloud`. Empty: invites only.
    pub provider: String,
    /// What a member may call through an rbac-proxy that asks `identity::authenticate`: the doors of the workers that
    /// serve the team, each of which asks `identity::verify` who comes in. Function ids, `*` for any characters.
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
        if config.data_path.trim().is_empty() {
            config.data_path = Self::default().data_path;
        }
        // A pattern as wide as this worker's own functions would hand members the team itself.
        for own in ["identity::member::invite", "identity::verify"] {
            if let Some(wide) = config
                .member_functions
                .iter()
                .find(|pattern| matches(pattern, own))
            {
                return Err(format!(
                    "member_functions: {wide} would let every member call {own}"
                ));
            }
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

/// Whether `pattern` (`*` is any run of characters) is all of `id`, as
/// rbac-proxy reads it.
fn matches(pattern: &str, id: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = id.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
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
    }

    #[test]
    fn a_setting_that_cannot_work_is_refused() {
        for wrong in [
            json!({ "provider": "III Cloud" }),
            json!({ "provider": "invite" }),
            json!({ "member_functions": ["*"] }),
            json!({ "member_functions": ["identity::*"] }),
            json!({ "members": [] }),
        ] {
            assert!(IdentityConfig::from_json(&wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_star_is_any_run_of_characters() {
        for (pattern, id) in [
            ("*::team::hello", "kanban::team::hello"),
            ("kanban::*", "kanban::"),
            ("a*b*c", "a-b-b-c"),
            ("exact", "exact"),
        ] {
            assert!(matches(pattern, id), "{pattern} {id}");
        }
        for (pattern, id) in [
            ("*::team::hello", "kanban::team::hello2"),
            ("exact", "exactly"),
            ("a*a", "a"),
            ("b*", "ab"),
        ] {
            assert!(!matches(pattern, id), "{pattern} {id}");
        }
    }
}
