//! Where Claude Code compacts a conversation by itself, as the turn says
//! (`auto_compact`, the harness's `claude_auto_compact`). It goes in the
//! settings file the conversation has for itself (`settings.rs`), which Claude
//! Code reads when it starts: nobody's own files change.
//!
//! - A size somebody chose in iii, or "only near the model's limit":
//!   `CLAUDE_CODE_AUTO_COMPACT_WINDOW`, which goes before every other setting.
//! - Claude Code's default, 400,000 tokens on a model with a 1M window:
//!   `modelSettings`, and only when the person's settings name no size. Claude
//!   Code picks it by itself since 2.1.334, but keeps 1M where it can't read its
//!   feature flags (T3 Code #65230).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cli::catalog::{self, WINDOW_VAR};
use crate::cli::sess::Launch;
use crate::cli::worker::Worker;

/// With it Claude Code compacts at a share of the model's window.
const SHARE_VAR: &str = "CLAUDE_AUTOCOMPACT_PCT_OVERRIDE";

/// A turn's `auto_compact`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoCompact {
    /// None: only near the model's limit.
    pub tokens: Option<u64>,
    /// Nobody chose it: the person's own Claude Code settings go first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub default: bool,
}

impl AutoCompact {
    /// None from a harness that doesn't say: Claude Code decides.
    pub fn from_turn(payload: &Value) -> Option<Self> {
        serde_json::from_value(payload.get("auto_compact")?.clone()).ok()
    }

    /// Into the conversation's settings; `own` are the person's files, the first
    /// one goes first. The variable is always written: a daemon started from
    /// another conversation's shell has that one's (`settings.rs`).
    pub fn apply(self, settings: &mut Value, own: &[Value]) {
        if !self.default {
            let tokens = self.tokens.unwrap_or(catalog::WINDOW);
            settings["env"][WINDOW_VAR] = json!(tokens.to_string());
            // A share of the window would compact below the size.
            settings["env"][SHARE_VAR] = json!("");
            return;
        }
        let theirs = own.iter().find_map(|own| own["env"].get(WINDOW_VAR));
        settings["env"][WINDOW_VAR] = theirs.cloned().unwrap_or_else(|| json!(""));
        let named = |model: &str| own.iter().any(|own| names_a_size(own, model));
        let sizes: serde_json::Map<String, Value> = catalog::model_ids()
            .filter(|model| !named(model))
            .map(|model| (model.into(), json!({ "autoCompactWindow": self.tokens })))
            .collect();
        if !sizes.is_empty() {
            settings["modelSettings"] = Value::Object(sizes);
        }
    }
}

/// Whether the person chose where `model` compacts, in a way Claude Code takes.
fn names_a_size(own: &Value, model: &str) -> bool {
    own["env"].get(SHARE_VAR).is_some_and(|share| share != "")
        || own["env"]
            .get(WINDOW_VAR)
            .and_then(catalog::var_size)
            .is_some()
        || own
            .get("autoCompactWindow")
            .and_then(catalog::setting_size)
            .is_some()
        || matches!(catalog::model_setting(own, model), Some(Some(_)))
}

/// The window Claude Code compacts `model` at with these settings files, the
/// first one going first: a variable, else a size, the model's own before the
/// file's. A file that names the variable decides it, also with an empty value.
/// Near it, that is: Claude Code keeps room for the summary. `None` for a model
/// whose window nobody said and no file sizes.
fn window_of(files: &[Value], model: &str) -> Option<u64> {
    let var = files.iter().find_map(|file| file["env"].get(WINDOW_VAR));
    let sizes = || {
        files.iter().find_map(|file| {
            catalog::model_setting(file, model).or_else(|| {
                let all = file.get("autoCompactWindow");
                all.and_then(catalog::setting_size).map(Some)
            })
        })
    };
    let size = var.and_then(catalog::var_size).or_else(|| sizes()?);
    let own = catalog::known_window(model);
    size.map(|size| size.min(own.unwrap_or(catalog::WINDOW)))
        .or(own)
}

/// Whether Claude Code runs with what the turn wants. A size nobody chose is
/// no reason to restart it: the next start takes it. Neither is any for one
/// started before each conversation had its own settings file: it may start
/// again on the shared one, and would with every message.
pub fn fits(want: Option<AutoCompact>, launch: Option<&Launch>) -> bool {
    let Some(launch) = launch.filter(|launch| launch.own_settings) else {
        return true;
    };
    want.is_none_or(|want| {
        let runs = launch.auto_compact;
        runs == Some(want) || (want.default && runs.is_none_or(|runs| runs.default))
    })
}

impl Worker {
    /// The window the conversation `id` compacts at on `model`, as it runs: by
    /// its own settings file and then the person's. `None` when nobody said.
    pub(crate) fn compact_window(&self, id: &str, model: &str) -> Option<u64> {
        let config = self.claude_config(id);
        let told = self.with(id, |s| {
            let launch = s.launch.as_ref()?;
            launch.auto_compact
        });
        match told.flatten() {
            None => return catalog::context_window(&config.config_dir, model),
            // Only near the model's limit: that is its own window, if known.
            Some(AutoCompact {
                tokens: None,
                default: false,
            }) => return catalog::known_window(model),
            Some(_) => {}
        }
        let mut files = vec![self.config.conversation_settings_file(id)];
        files.extend(self.persons_files(id));
        window_of(&own_settings(&files), model)
    }
}

/// The person's settings files for a conversation in `cwd`; one that is missing
/// or can't be read names nothing.
pub fn own_settings(files: &[PathBuf]) -> Vec<Value> {
    files
        .iter()
        .filter_map(|file| std::fs::read(file).ok())
        .filter_map(|bytes| serde_json::from_slice(&bytes).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPUS: &str = "claude-opus-5-6";

    fn said(value: Value) -> AutoCompact {
        AutoCompact::from_turn(&json!({ "auto_compact": value })).unwrap()
    }

    /// The conversation's settings, and the window it gets with them.
    fn applied(auto: Value, own: &[Value]) -> (Value, u64) {
        let mut settings = json!({ "env": { "III_SESSION_ID": "s" } });
        said(auto).apply(&mut settings, own);
        assert_eq!(settings["env"]["III_SESSION_ID"], "s");
        let files: Vec<Value> = [&settings].into_iter().chain(own).cloned().collect();
        let window = window_of(&files, OPUS).unwrap();
        (settings, window)
    }

    // Prevents: a size chosen in iii that a setting of the person's outranks,
    // or "only at the model's limit" that still compacts at 400k.
    #[test]
    fn a_size_chosen_in_iii_goes_before_everything() {
        let own = [
            json!({ "autoCompactWindow": 300_000 }),
            json!({ "env": { WINDOW_VAR: "200k", SHARE_VAR: "50" } }),
        ];
        for (tokens, written, window) in [
            (json!(160_000), "160000", 160_000),
            (json!(20_000), "20000", 100_000),
            (json!(2_000_000), "2000000", 1_000_000),
            (Value::Null, "1000000", 1_000_000),
        ] {
            let (settings, compacts_at) = applied(json!({ "tokens": tokens }), &own);
            assert_eq!(settings["env"][WINDOW_VAR], written);
            assert_eq!(settings["env"][SHARE_VAR], "");
            assert_eq!(compacts_at, window);
        }
    }

    // Prevents: Claude Code's default over a size the person saved, or a value
    // Claude Code ignores keeping the default away; and a chosen size of
    // another conversation, from the daemon's environment.
    #[test]
    fn the_default_leaves_a_size_of_the_persons_alone() {
        let default = || json!({ "tokens": 400_000, "default": true });
        let var = |value: &str| json!({ "env": { WINDOW_VAR: value } });
        for (own, window) in [
            (json!({ "model": "opus" }), 400_000),
            (json!({ "autoCompactWindow": 50_000 }), 400_000),
            (var("0"), 400_000),
            (json!({ "autoCompactWindow": 600_000 }), 600_000),
            (var("600k"), 600_000),
        ] {
            let (settings, compacts_at) = applied(default(), &[json!({}), own.clone()]);
            assert_eq!(compacts_at, window, "{own}");
            let theirs = own["env"][WINDOW_VAR].as_str().unwrap_or_default();
            assert_eq!(settings["env"][WINDOW_VAR], theirs, "{own}");
            let given = settings["modelSettings"].get(OPUS).is_some();
            assert_eq!(given, window == 400_000, "{own}");
        }
        // The folder's file goes before the person's, whatever each names.
        let files = [
            json!({ "autoCompactWindow": 200_000 }),
            json!({ "modelSettings": { "opus": { "autoCompactWindow": 600_000 } } }),
        ];
        assert_eq!(applied(default(), &files).1, 200_000);

        let share = json!({ "env": { SHARE_VAR: "80" } });
        let (settings, _) = applied(default(), &[share]);
        assert!(settings.get("modelSettings").is_none());

        let own = json!({ "modelSettings": { "opus": { "autoCompactWindow": 600_000 } } });
        let (settings, window) = applied(default(), &[own]);
        assert_eq!(window, 600_000);
        assert!(settings["modelSettings"].get("claude-haiku-5-5").is_some());
    }

    // Prevents: a window made up for a model nobody described, and a smaller
    // model's meter at a size it doesn't have.
    #[test]
    fn a_window_is_the_models_own_at_most_and_none_when_nobody_said() {
        let chosen = json!({ "env": { WINDOW_VAR: "500000" } });
        let none = json!({});
        for (model, sized, unsized_) in [
            (OPUS, Some(500_000), Some(1_000_000)),
            ("claude-opus-4-6", Some(200_000), Some(200_000)),
            ("claude-opus-4-6[1m]", Some(500_000), Some(1_000_000)),
            ("gateway-model", Some(500_000), None),
        ] {
            assert_eq!(
                window_of(std::slice::from_ref(&chosen), model),
                sized,
                "{model}"
            );
            assert_eq!(
                window_of(std::slice::from_ref(&none), model),
                unsized_,
                "{model}"
            );
        }
    }

    // Prevents: every chat restarted after an update for a size nobody chose,
    // and one that can't take a size restarted with every message.
    #[test]
    fn only_a_chosen_size_restarts_claude_code() {
        let launch = |auto: Option<&Value>, own_settings: bool| -> Launch {
            let mut launch = json!({ "version": 1, "hooks": false, "stream": false,
                "model": null, "effort": null, "own_settings": own_settings });
            if let Some(auto) = auto {
                launch["auto_compact"] = auto.clone();
            }
            serde_json::from_value(launch).unwrap()
        };
        let default = json!({ "tokens": 400_000, "default": true });
        let chosen = json!({ "tokens": 160_000 });
        let fits = |want: &Value, runs: Option<&Value>| {
            fits(Some(said(want.clone())), Some(&launch(runs, true)))
        };
        assert!(fits(&default, None));
        assert!(fits(&default, Some(&default)));
        assert!(fits(&chosen, Some(&chosen)));
        assert!(!fits(&chosen, None));
        assert!(!fits(&chosen, Some(&default)));
        // Taken back: the chosen size goes.
        assert!(!fits(&default, Some(&chosen)));
        let chosen = Some(said(chosen));
        assert!(super::fits(None, Some(&launch(None, true))));
        assert!(super::fits(chosen, Some(&launch(None, false))));
        assert!(super::fits(chosen, None));
    }
}
