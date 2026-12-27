//! The options picked for a conversation's model, as Claude Code starts with
//! them.
//!
//! How a pick reaches Claude Code, checked on 2.1.357 by the requests it
//! then sends:
//!
//! - `effort`: `claude --effort`. The person's `CLAUDE_CODE_EFFORT_LEVEL`
//!   would win over the flag, so the conversation's own settings file
//!   empties it.
//! - `ultracode`, `fastMode`, `thinking`: the settings `ultracode`,
//!   `fastMode` and `alwaysThinkingEnabled` in that file, which wins over
//!   the person's `settings.json` and is read anew at each start.
//! - `contextWindow`: `claude --model`, with `[1m]` or without.
//!
//! The person's own files are never written.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::options::{starts_fast, starts_thinking};
use crate::cli::catalog;
use crate::cli::sess::Launch;

/// The variable that wins over `--effort`.
const EFFORT_VAR: &str = "CLAUDE_CODE_EFFORT_LEVEL";

/// The switches a conversation has for itself. `None`: nothing was picked,
/// so the person's own settings decide.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Options {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ultracode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast_mode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<bool>,
}

impl Options {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The person's own, by the `settings.json` in `config_dir`; `None`
    /// where it does not say what `model` does.
    pub(crate) fn own(config_dir: &Path, model: Option<&str>) -> Self {
        let settings = catalog::settings(config_dir);
        Self {
            ultracode: Some(settings["ultracode"] == true),
            fast_mode: model.and_then(|m| starts_fast(&settings, m)),
            thinking: Some(starts_thinking(&settings)),
        }
    }

    /// What of them an agent's sub-agent gets (`delegated.rs`): neither the
    /// switch that lets it start any number of sub-agents of its own, with
    /// fewer questions, nor the one that spends beyond the person's plan.
    pub fn delegated(self) -> Self {
        Self {
            ultracode: self.ultracode.filter(|on| !on),
            fast_mode: self.fast_mode.filter(|on| !on),
            ..self
        }
    }

    /// For the words of a start: `, Ultracode, fast mode, no thinking`.
    pub fn words(&self) -> String {
        [
            (self.ultracode == Some(true), ", Ultracode"),
            (self.fast_mode == Some(true), ", fast mode"),
            (self.thinking == Some(false), ", no thinking"),
        ]
        .into_iter()
        .filter_map(|(on, words)| on.then_some(words))
        .collect()
    }
}

/// What a session was started with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Started {
    #[serde(default, skip_serializing_if = "Options::is_empty")]
    pub picked: Options,
    /// What the person's own settings said then, where nothing was picked.
    #[serde(default, skip_serializing_if = "Options::is_empty")]
    pub own: Options,
}

impl Started {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether it was started in fast mode, by a pick or by the settings.
    pub fn fast(&self) -> bool {
        self.picked.fast_mode.or(self.own.fast_mode) == Some(true)
    }

    /// Whether the session runs as one started now with `picked` would, with
    /// `own` in the person's settings. A change of those alone is none.
    pub fn runs(&self, picked: Options, own: Options) -> bool {
        let same =
            |was: Option<bool>, now: Option<bool>, own_was: Option<bool>, own: Option<bool>| {
                // A session from before these were recorded ran at the settings'.
                let ran = was.or(own_was).or(own);
                was == now || ran.is_some_and(|on| now.or(own) == Some(on))
            };
        let (was, own_was) = (self.picked, self.own);
        same(
            was.ultracode,
            picked.ultracode,
            own_was.ultracode,
            own.ultracode,
        ) && same(
            was.fast_mode,
            picked.fast_mode,
            own_was.fast_mode,
            own.fast_mode,
        ) && same(
            was.thinking,
            picked.thinking,
            own_was.thinking,
            own.thinking,
        )
    }
}

/// What the conversation's settings file has of the picks.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct InFile {
    pub options: Options,
    /// It starts with `--effort`.
    pub names_effort: bool,
}

impl InFile {
    pub fn of(launch: Option<&Launch>) -> Self {
        launch.map_or_else(Self::default, |l| Self {
            options: l.options.picked,
            names_effort: l.effort.is_some(),
        })
    }

    pub fn write(self, settings: &mut Value) {
        let Options {
            ultracode,
            fast_mode,
            thinking,
        } = self.options;
        for (key, value) in [
            ("ultracode", ultracode),
            ("fastMode", fast_mode),
            ("alwaysThinkingEnabled", thinking),
        ] {
            if let Some(on) = value {
                settings[key] = json!(on);
            }
        }
        if self.names_effort {
            settings["env"][EFFORT_VAR] = json!("");
        }
    }
}

#[cfg(test)]
mod tests;
