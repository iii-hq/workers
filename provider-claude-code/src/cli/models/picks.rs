//! What a turn's `model_options` picked, against what its model has
//! (`options.rs`): an option the model does not have is left out, and the
//! Chat is told; a value the option does not have refuses the turn.

use std::sync::Arc;

use llm_router::types::options::{EFFORT, FAST_MODE};
use serde_json::{Value, json};

use super::effort::Fit;
use super::options::{
    CONTEXT_WINDOW, LARGE, LARGE_SUFFIX, SMALL, THINKING, ULTRACODE, both_windows, large_is_off,
    row_id, starts_large, starts_thinking,
};
use super::started::Options;
use crate::cli::catalog;
use crate::cli::sess::Want;
use crate::cli::worker::Worker;

/// The state picked for the switch `label`.
fn on_or_off(value: &Value, label: &str) -> Result<bool, String> {
    value
        .as_bool()
        .ok_or_else(|| format!("{label} is on or off (true or false), not {value}."))
}

/// Whether the window picked is the large one.
fn is_large(value: &Value) -> Result<bool, String> {
    match value.as_str().map(str::trim) {
        Some(LARGE) => Ok(true),
        Some(SMALL) => Ok(false),
        _ => Err(format!(
            "There is no context window {value}; choose one of: {SMALL}, {LARGE}."
        )),
    }
}

/// The effort an older client's turn names, which has no `model_options`.
fn older_effort(payload: &Value) -> Option<&Value> {
    let named = ["reasoning_effort", "thinking_level"].map(|key| &payload[key]);
    named.into_iter().find(|effort| !effort.is_null())
}

/// What the turn of `payload` says of the picks, beside those `kept`: its own
/// list, or an older client's effort with the switches as they were.
fn said(payload: &Value, kept: Option<&Value>) -> Option<Value> {
    let picks = &payload["model_options"];
    if picks.is_array() {
        return Some(picks.clone());
    }
    let effort = older_effort(payload)?;
    let mut picks = kept?.as_array()?.clone();
    picks.retain(|pick| pick["id"] != EFFORT);
    picks.push(json!({ "id": EFFORT, "value": effort }));
    Some(Value::Array(picks))
}

impl Worker {
    /// Why the turn of `payload` cannot start for what it picked. Not for
    /// one that follows what Claude Code already does (a prompt typed in the
    /// terminal, output that started by itself): it starts nothing.
    pub(crate) fn picks_refusal(&self, payload: &Value) -> Option<String> {
        let id = payload["session_id"].as_str().unwrap_or_default();
        if self.follows(id, payload) {
            return None;
        }
        self.picked(id, payload).err()
    }

    /// What the turn of `payload` wants Claude Code to run with, and what
    /// [`Self::tell_picks`] tells the Chat of it. One that was refused never
    /// gets here ([`Self::picks_refusal`]), but for a turn that starts
    /// nothing.
    pub(crate) fn turn_want(&self, id: &str, payload: &Value) -> (Want, Option<String>) {
        let (mut want, told) = self.picked(id, payload).unwrap_or_default();
        want.skip_permissions = crate::cli::skip::from_turn(payload);
        want.auto_compact = crate::cli::window::AutoCompact::from_turn(payload);
        (want, (!told.is_empty()).then(|| told.join(" ")))
    }

    /// Keeps what the turn of `payload` picked for the turns that say
    /// nothing of it; whether that is new.
    pub(crate) fn keep_picks(&self, id: &str, payload: &Value) -> bool {
        if self.follows(id, payload) {
            return false;
        }
        self.with(id, |s| {
            let next = said(payload, s.picks.as_ref());
            let new = next.is_some() && s.picks != next;
            if new {
                s.picks = next;
            }
            new
        }) == Some(true)
    }

    fn picked(&self, id: &str, payload: &Value) -> Result<(Want, Vec<String>), String> {
        let settings = catalog::settings(&self.config.config_dir);
        let (launch, delegated, kept) = self
            .with(id, |s| (s.launch.clone(), s.delegated, s.picks.clone()))
            .unwrap_or_default();
        // A turn that names none keeps the last ones.
        let picks = match said(payload, kept.as_ref()) {
            Some(picks) => picks,
            None if older_effort(payload).is_some() => Value::Null,
            None => kept.unwrap_or_default(),
        };
        let payload = &json!({
            "provider": payload["provider"],
            "model": payload["model"],
            "thinking_level": payload["thinking_level"],
            "reasoning_effort": payload["reasoning_effort"],
            "model_options": picks,
        });
        let runs_on = launch.as_ref().and_then(|l| l.model.clone());
        let picks = payload["model_options"].as_array();
        let window = picks
            .into_iter()
            .flatten()
            .find(|pick| pick["id"] == CONTEXT_WINDOW)
            .map(|pick| &pick["value"]);
        let named = self.turn_model(payload);
        // A window picked with no model is for the one it runs on.
        let named = named.or_else(|| window.and(runs_on.clone()));
        let model = match named {
            Some(model) if both_windows(&model) => {
                let large = match window.filter(|_| !large_is_off(&settings)) {
                    Some(window) => is_large(window)?,
                    None => self.keeps_large(&settings, &model, picks, runs_on.as_deref()),
                };
                let suffix = if large { LARGE_SUFFIX } else { "" };
                Some(format!("{}{suffix}", catalog::bare(&model)))
            }
            named => named,
        };

        let Fit { mut effort, told } = self.fitted(id, payload, model.as_deref())?;
        let mut told: Vec<String> = told.into_iter().collect();
        let runs = model.clone().or(runs_on);
        let listed = runs.as_deref().and_then(|m| super::listed(&self.config, m));
        let applied = runs
            .as_deref()
            .and_then(|m| super::applied(&self.config, m));
        let name = runs.as_deref().map_or_else(
            || "The model".to_string(),
            |m| super::name(&self.config, &row_id(m)),
        );

        let mut options = picks.map(|_| Options::default());
        if let (Some(picks), Some(options)) = (picks, &mut options) {
            for pick in picks {
                let value = &pick["value"];
                let id = pick["id"].as_str().unwrap_or_default();
                // `None`: nobody said whether the model has it. Claude Code
                // leaves out what it does not have.
                let (label, has, into) = match id {
                    EFFORT => continue,
                    CONTEXT_WINDOW
                        if runs.as_deref().is_some_and(both_windows)
                            && !large_is_off(&settings) =>
                    {
                        continue;
                    }
                    ULTRACODE => (
                        "Ultracode",
                        applied.as_ref().map(|a| a.ultracode_available),
                        &mut options.ultracode,
                    ),
                    FAST_MODE => (
                        "Fast Mode",
                        listed.as_ref().and_then(|m| m.fast),
                        &mut options.fast_mode,
                    ),
                    THINKING => (
                        "Thinking",
                        listed.as_ref().and_then(|m| m.thinking_off),
                        &mut options.thinking,
                    ),
                    other => {
                        told.push(format!("{name} has no option \"{other}\": it is ignored."));
                        continue;
                    }
                };
                if has == Some(false) {
                    told.push(format!("{name} has no option \"{label}\": it is ignored."));
                    continue;
                }
                *into = Some(on_or_off(value, label)?);
            }
            if delegated && options.delegated() != *options {
                *options = options.delegated();
                told.push(
                    "An agent's sub-agent cannot turn on Ultracode or Fast Mode: that is left out."
                        .to_string(),
                );
            }
        }

        // Opus 5 without thinking has no effort above high: Claude Code
        // would lower it without a word.
        let thinks = options
            .or(launch.map(|l| l.options.picked))
            .and_then(|o| o.thinking)
            .unwrap_or_else(|| starts_thinking(&settings));
        let opus_5 = runs
            .as_deref()
            .is_some_and(|m| crate::curated::base_id(catalog::bare(m)) == "claude-opus-5");
        if opus_5
            && !thinks
            && let Some(asked) = effort.take_if(|e| matches!(e.as_str(), "xhigh" | "max"))
        {
            told.push(format!(
                "{name} has no \"{asked}\" effort without thinking, so it runs at \"high\"."
            ));
            effort = Some("high".to_string());
        }
        let want = Want {
            model,
            effort,
            skip_permissions: None,
            options,
            auto_compact: None,
        };
        Ok((want, told))
    }

    /// Whether `model`, which has both windows, runs on the large one when
    /// the turn picks none: its name asks for it; a turn that says nothing
    /// of its options keeps what the conversation has; else its default.
    fn keeps_large(
        &self,
        settings: &Value,
        model: &str,
        picks: Option<&Vec<Value>>,
        runs_on: Option<&str>,
    ) -> bool {
        if model.ends_with(LARGE_SUFFIX) {
            return true;
        }
        if let Some(runs_on) = runs_on.filter(|on| picks.is_none() && row_id(on) == model) {
            return runs_on.ends_with(LARGE_SUFFIX);
        }
        super::listed(&self.config, model).is_some_and(|m| starts_large(settings, &m))
    }

    /// Tells the Chat what of the picks the model does not have: once, not
    /// at every turn that picks the same.
    pub(crate) fn tell_picks(self: &Arc<Self>, id: &str, told: Option<String>) {
        let news = self.with(id, |s| {
            let news = told.is_some() && s.picks_told != told;
            s.picks_told.clone_from(&told);
            news
        });
        if let Some(line) = told.filter(|_| news == Some(true)) {
            let (me, id) = (self.clone(), id.to_string());
            tokio::spawn(async move { me.notice(&id, &line).await });
        }
    }
}

#[cfg(test)]
mod tests;
