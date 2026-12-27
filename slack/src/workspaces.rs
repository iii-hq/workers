//! Several Slack workspaces in one worker. The top-level `bot_token` /
//! `user_token` / `api_base_url` are the default workspace, as they always were;
//! `workspaces` adds named ones, and `default_workspace` may name one of those as
//! the default instead. Every function takes an optional `workspace`; absent
//! means the default. The name `default` always means the default workspace. The
//! bridge serves the default workspace only.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::config::{WorkerConfig, api_base};

/// The name that always selects the default workspace.
pub const DEFAULT_NAME: &str = "default";

/// One named workspace's credentials.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceConfig {
    /// Bot token (`xoxb-`) for this workspace. Literal, `${ENV}`, or `secret://NAME`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_token: Option<String>,
    /// User token (`xoxp-`) for this workspace. Literal, `${ENV}`, or `secret://NAME`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_token: Option<String>,
    /// The top-level `observe_as_person`, for this workspace.
    #[serde(default)]
    pub observe_as_person: bool,
    /// Slack Web API root for this workspace; the top-level `api_base_url` when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_base_url: Option<String>,
}

/// The credentials one call uses, resolved from the configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace<'a> {
    /// `default` for the top-level tokens, else the entry's name.
    pub name: &'a str,
    pub is_default: bool,
    /// The top-level tokens, not a `workspaces` entry (even one named `default`).
    pub top_level: bool,
    pub bot_token: Option<&'a str>,
    pub user_token: Option<&'a str>,
    observe_as_person: bool,
    pub api_base_url: &'a str,
}

impl Workspace<'_> {
    pub fn has_bot(&self) -> bool {
        self.bot_token.is_some()
    }

    pub fn has_user(&self) -> bool {
        self.user_token.is_some()
    }

    /// Whether an observer may have something read with the user token: only
    /// when a person said so. Without a bot it is all there is.
    pub fn observers_read_as_person(&self) -> bool {
        self.observe_as_person || !self.has_bot()
    }

    /// The configuration path of one of this workspace's fields, for messages.
    pub fn field(&self, field: &str) -> String {
        if self.top_level {
            field.to_string()
        } else {
            format!("workspaces.{}.{field}", self.name)
        }
    }

    /// The validated API root, without a trailing slash.
    pub fn api_base(&self) -> Result<String, String> {
        api_base(self.api_base_url).map_err(|e| format!("{}: {e}", self.field("api_base_url")))
    }
}

/// `^[a-z0-9][a-z0-9_-]{0,63}$`.
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= 64
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
}

fn set(value: Option<&str>) -> Option<&str> {
    value.filter(|v| !v.trim().is_empty())
}

impl WorkerConfig {
    fn top_level(&self) -> Workspace<'_> {
        Workspace {
            name: DEFAULT_NAME,
            is_default: true,
            top_level: true,
            bot_token: set(Some(self.bot_token.as_str())),
            user_token: set(self.user_token.as_deref()),
            observe_as_person: self.observe_as_person,
            api_base_url: &self.api_base_url,
        }
    }

    fn entry<'a>(&'a self, name: &'a str, entry: &'a WorkspaceConfig) -> Workspace<'a> {
        Workspace {
            name,
            is_default: self.default_workspace.as_deref() == Some(name),
            top_level: false,
            bot_token: set(entry.bot_token.as_deref()),
            user_token: set(entry.user_token.as_deref()),
            observe_as_person: entry.observe_as_person,
            api_base_url: entry
                .api_base_url
                .as_deref()
                .filter(|url| !url.trim().is_empty())
                .unwrap_or(&self.api_base_url),
        }
    }

    /// The default workspace: the entry `default_workspace` names, else the
    /// top-level tokens. (An unknown `default_workspace` fails [`Self::validate`];
    /// here it falls back to the top level.)
    pub fn default_ws(&self) -> Workspace<'_> {
        self.default_workspace
            .as_deref()
            .and_then(|name| self.workspaces.get_key_value(name))
            .map(|(name, entry)| self.entry(name, entry))
            .unwrap_or_else(|| self.top_level())
    }

    /// The workspace a call names; `None` or `default` is the default one. An
    /// unknown name is an error listing the configured names.
    pub fn workspace(&self, name: Option<&str>) -> Result<Workspace<'_>, String> {
        let name = name.map(str::trim).filter(|n| !n.is_empty());
        match name {
            None | Some(DEFAULT_NAME) => Ok(self.default_ws()),
            Some(name) => match self.workspaces.get_key_value(name) {
                Some((name, entry)) => Ok(self.entry(name, entry)),
                None => Err(format!(
                    "unknown workspace {name:?}; configured: {}",
                    self.workspace_names().join(", ")
                )),
            },
        }
    }

    /// Every workspace's name, the default first.
    pub fn workspace_names(&self) -> Vec<String> {
        self.all_workspaces()
            .iter()
            .map(|w| w.name.to_string())
            .collect()
    }

    /// Every workspace, the default first.
    pub fn all_workspaces(&self) -> Vec<Workspace<'_>> {
        let default = self.default_ws();
        let others = self
            .workspaces
            .iter()
            .filter(|(name, _)| name.as_str() != default.name)
            .map(|(name, entry)| self.entry(name, entry));
        std::iter::once(default.clone()).chain(others).collect()
    }

    /// The workspace part of [`WorkerConfig::validate`].
    pub(crate) fn validate_workspaces(&self) -> Result<(), String> {
        let top = self.top_level();
        let top_has_tokens = top.has_bot() || top.has_user();
        for (name, entry) in &self.workspaces {
            if !valid_name(name) {
                return Err(format!(
                    "workspace name {name:?} must match ^[a-z0-9][a-z0-9_-]{{0,63}}$"
                ));
            }
            let ws = self.entry(name, entry);
            if !ws.has_bot() && !ws.has_user() {
                return Err(format!(
                    "workspace {name}: set bot_token or user_token (or both)"
                ));
            }
            ws.api_base()?;
        }
        match self.default_workspace.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            Some(name) if !self.workspaces.contains_key(name) => Err(format!(
                "default_workspace {name:?} is not in workspaces (configured: {})",
                self.workspaces
                    .keys()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            Some(name) if top_has_tokens => Err(format!(
                "default_workspace is {name}, so the top-level bot_token and user_token must be empty; put the tokens in one place"
            )),
            // `default` always means the default workspace, so an entry with that name would be
            // listed but never reached: a call naming it would get the default instead.
            Some(name) if name != DEFAULT_NAME && self.workspaces.contains_key(DEFAULT_NAME) => {
                Err(format!(
                    "a workspace named default must also be default_workspace (it is {name}): the name default always means the default workspace"
                ))
            }
            Some(_) => Ok(()),
            None if self.workspaces.contains_key(DEFAULT_NAME) => Err(
                "a workspace named default must also be default_workspace: the name default always means the default workspace".into(),
            ),
            None if !top_has_tokens => Err(format!(
                "set bot_token or user_token (or both) in configuration, or export {} or {}",
                crate::config::BOT_TOKEN_ENV,
                crate::config::USER_TOKEN_ENV
            )),
            None => Ok(()),
        }
    }
}

/// An ordered map, so listings and the schema example are stable.
pub type Workspaces = BTreeMap<String, WorkspaceConfig>;

#[cfg(test)]
mod tests {
    use super::*;

    fn ws(bot: Option<&str>, user: Option<&str>) -> WorkspaceConfig {
        WorkspaceConfig {
            bot_token: bot.map(str::to_string),
            user_token: user.map(str::to_string),
            observe_as_person: false,
            api_base_url: None,
        }
    }

    fn two() -> WorkerConfig {
        WorkerConfig {
            user_token: Some("xoxp-top".into()),
            workspaces: [
                ("acme".to_string(), ws(None, Some("secret://ACME_USER"))),
                (
                    "gov".to_string(),
                    WorkspaceConfig {
                        api_base_url: Some("https://slack-gov.com/api".into()),
                        ..ws(Some("xoxb-gov"), None)
                    },
                ),
            ]
            .into(),
            ..WorkerConfig::default()
        }
    }

    #[test]
    fn names_follow_the_pattern() {
        for ok in ["a", "acme", "team-2", "x_y", "0", &"a".repeat(64)] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in ["", "Acme", "-a", "_a", "a b", "a.b", &"a".repeat(65)] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    #[test]
    fn calls_select_a_workspace_or_the_default() {
        let cfg = two();
        cfg.validate().unwrap();
        let default = cfg.workspace(None).unwrap();
        assert_eq!(default.name, "default");
        assert_eq!(default.user_token, Some("xoxp-top"));
        assert_eq!(cfg.workspace(Some("default")).unwrap(), default);
        let acme = cfg.workspace(Some("acme")).unwrap();
        assert_eq!(acme.user_token, Some("secret://ACME_USER"));
        assert_eq!(acme.api_base_url, "https://slack.com/api");
        assert_eq!(acme.field("user_token"), "workspaces.acme.user_token");
        let gov = cfg.workspace(Some("gov")).unwrap();
        assert_eq!(gov.api_base_url, "https://slack-gov.com/api");
        assert_eq!(cfg.workspace_names(), ["default", "acme", "gov"]);
    }

    #[test]
    fn an_unknown_workspace_lists_the_configured_names() {
        let error = two().workspace(Some("nope")).unwrap_err();
        assert_eq!(
            error,
            "unknown workspace \"nope\"; configured: default, acme, gov"
        );
    }

    #[test]
    fn default_workspace_names_an_entry_instead_of_the_top_level() {
        let cfg = WorkerConfig {
            user_token: None,
            default_workspace: Some("acme".into()),
            ..two()
        };
        cfg.validate().unwrap();
        let default = cfg.workspace(None).unwrap();
        assert_eq!(default.name, "acme");
        assert!(default.is_default);
        assert_eq!(cfg.workspace(Some("default")).unwrap(), default);
        assert_eq!(cfg.workspace_names(), ["acme", "gov"]);
        assert!(!cfg.has_bot(), "the bridge follows the default workspace");
    }

    #[test]
    fn an_entry_named_default_reports_its_own_fields() {
        let cfg = WorkerConfig {
            default_workspace: Some("default".into()),
            workspaces: [("default".to_string(), ws(None, Some("xoxp-default")))].into(),
            ..WorkerConfig::default()
        };
        let default = cfg.workspace(None).unwrap();
        assert_eq!(default.field("user_token"), "workspaces.default.user_token");
        assert_eq!(cfg.top_level().field("user_token"), "user_token");
    }

    #[test]
    fn an_entry_named_default_must_be_the_default_workspace() {
        let named = |default: &str| WorkerConfig {
            default_workspace: Some(default.into()),
            workspaces: [
                ("default".to_string(), ws(None, Some("xoxp-default"))),
                ("team".to_string(), ws(None, Some("xoxp-team"))),
            ]
            .into(),
            ..WorkerConfig::default()
        };
        let error = named("team").validate().unwrap_err();
        assert!(
            error.contains("a workspace named default must also be default_workspace"),
            "{error}"
        );
        let cfg = named("default");
        cfg.validate().unwrap();
        assert_eq!(
            cfg.workspace(Some("default")).unwrap().user_token,
            Some("xoxp-default")
        );
        assert_eq!(
            cfg.workspace(Some("team")).unwrap().user_token,
            Some("xoxp-team")
        );
    }

    #[test]
    fn invalid_workspace_settings_are_refused() {
        let base = two();
        let cases = [
            WorkerConfig {
                default_workspace: Some("nope".into()),
                user_token: None,
                ..base.clone()
            },
            WorkerConfig {
                default_workspace: Some("acme".into()),
                ..base.clone()
            },
            WorkerConfig {
                workspaces: [("Bad Name".to_string(), ws(Some("x"), None))].into(),
                ..base.clone()
            },
            WorkerConfig {
                workspaces: [("empty".to_string(), ws(None, Some(" ")))].into(),
                ..base.clone()
            },
            WorkerConfig {
                workspaces: [("default".to_string(), ws(Some("x"), None))].into(),
                ..base.clone()
            },
            WorkerConfig {
                workspaces: [(
                    "plain".to_string(),
                    WorkspaceConfig {
                        api_base_url: Some("http://slack.com/api".into()),
                        ..ws(Some("x"), None)
                    },
                )]
                .into(),
                ..base.clone()
            },
            WorkerConfig {
                user_token: None,
                ..base.clone()
            },
        ];
        for cfg in cases {
            assert!(cfg.validate().is_err(), "{cfg:?}");
        }
    }

    #[test]
    fn a_top_level_only_config_is_unchanged() {
        let cfg = WorkerConfig::from_yaml("bot_token: xoxb-1\n").unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.workspace_names(), ["default"]);
        let default = cfg.workspace(None).unwrap();
        assert_eq!(default.bot_token, Some("xoxb-1"));
        assert_eq!(default.field("bot_token"), "bot_token");
        assert!(
            !cfg.to_json()
                .as_object()
                .unwrap()
                .contains_key("workspaces")
        );
    }
}
