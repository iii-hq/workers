//! The effort a Chat turn asks for, as `claude --effort` takes it. Claude
//! Code ignores a word it does not know with a warning nobody in the Chat
//! sees, so one the model does not have never gets there: it is lowered, and
//! the Chat is told, or the turn is refused.

use std::sync::Arc;

use serde_json::Value;

use super::Listed;
use crate::cli::config::PROVIDER;
use crate::cli::js;
use crate::cli::turns::marker_entry_id;
use crate::cli::worker::Worker;

/// The efforts `claude --effort` takes, lowest first (2.1.357).
pub const LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

fn rank(level: &str) -> Option<usize> {
    LEVELS.iter().position(|l| *l == level)
}

/// The effort `payload` names: the model's own word, which the Chat sends as
/// `provider_options["claude-code"].reasoning_effort`, before the shared
/// `thinking_level`, which has none for `max`. Claude Code has no word for
/// no thinking: its lowest effort is the closest.
fn asked(payload: &Value) -> Result<Option<String>, String> {
    let own = &payload["provider_options"][PROVIDER]["reasoning_effort"];
    let named = if own.is_null() {
        &payload["thinking_level"]
    } else {
        own
    };
    let word = match named {
        Value::Null => return Ok(None),
        Value::String(word) => js::trim(word).to_ascii_lowercase(),
        other => return Err(format!("The effort must be a word, not {other}.")),
    };
    Ok(match word.as_str() {
        "" | "default" => None,
        "off" | "minimal" => Some("low".to_string()),
        _ => Some(word),
    })
}

/// What a model runs at when `asked` for an effort.
#[derive(Debug, Default, PartialEq)]
struct Fit {
    effort: Option<String>,
    /// What the Chat is told when it is not the one asked for.
    told: Option<String>,
}

/// `level` on `model`; `None` is a model nobody described, which gets any
/// effort Claude Code knows. An error for a word that is no effort.
fn fit(level: &str, model: Option<&Listed>) -> Result<Fit, String> {
    let as_asked = Fit {
        effort: Some(level.to_string()),
        told: None,
    };
    let efforts = model.map(|m| m.efforts.as_slice()).unwrap_or_default();
    if efforts.iter().any(|e| e == level) {
        return Ok(as_asked);
    }
    let Some(asked) = rank(level) else {
        let known = if efforts.is_empty() {
            LEVELS.join(", ")
        } else {
            efforts.join(", ")
        };
        return Err(format!(
            "Claude Code has no effort \"{level}\"; choose one of: {known}."
        ));
    };
    let Some(model) = model else {
        return Ok(as_asked);
    };
    let below = efforts
        .iter()
        .filter(|e| rank(e).is_some_and(|r| r < asked))
        .max_by_key(|e| rank(e));
    let lowest = || {
        efforts
            .iter()
            .min_by_key(|e| rank(e).unwrap_or(LEVELS.len()))
    };
    let Some(runs) = below.or_else(lowest) else {
        return Ok(Fit {
            effort: None,
            told: Some(format!(
                "{} has no effort to choose, so \"{level}\" does not apply to it.",
                model.name
            )),
        });
    };
    Ok(Fit {
        effort: Some(runs.clone()),
        told: Some(format!(
            "{} has no \"{level}\" effort, so it runs at \"{runs}\".",
            model.name
        )),
    })
}

impl Worker {
    /// The model the turn of `payload` names, as `claude --model` takes it.
    pub(crate) fn turn_model(&self, payload: &Value) -> Option<String> {
        let provider = payload["provider"].as_str();
        let name = payload["model"].as_str()?;
        if provider.is_some_and(|p| p != PROVIDER) {
            return None;
        }
        super::id_for(&self.config, name)
    }

    /// Why the turn of `payload` cannot start for the effort it names. Not
    /// for one that follows what Claude Code already does (a prompt typed in
    /// the terminal, output that started by itself): it starts nothing.
    pub(crate) fn effort_refusal(&self, payload: &Value) -> Option<String> {
        let id = payload["session_id"].as_str().unwrap_or_default();
        let entry = payload["user_entry_id"].as_str().unwrap_or_default();
        let follows = self.with(id, |s| {
            s.external.iter().any(|k| marker_entry_id(k) == entry)
        });
        if follows == Some(true) {
            return None;
        }
        let model = self.turn_model(payload);
        self.fitted(id, payload, model.as_deref()).err()
    }

    /// The effort the turn of `payload` runs at on `model`, or on the one
    /// the conversation `id` runs on, and what [`Self::tell_effort`] tells
    /// the Chat of it. One that was refused never gets here
    /// ([`Self::effort_refusal`]), but for a turn that starts nothing.
    pub(crate) fn turn_effort(
        &self,
        id: &str,
        payload: &Value,
        model: Option<&str>,
    ) -> (Option<String>, Option<String>) {
        let fit = self.fitted(id, payload, model).unwrap_or_default();
        (fit.effort, fit.told)
    }

    fn fitted(&self, id: &str, payload: &Value, model: Option<&str>) -> Result<Fit, String> {
        match asked(payload)? {
            Some(level) => fit(&level, self.described(id, model).as_ref()),
            None => Ok(Fit::default()),
        }
    }

    /// The effort `kept` from the conversation's last start, on `model`.
    pub(crate) fn kept_effort(&self, kept: &str, model: Option<&str>) -> Option<String> {
        let described = model.and_then(|m| super::described(&self.config, m));
        match fit(kept, described.as_ref()) {
            Ok(fit) => fit.effort,
            Err(_) => Some(kept.to_string()),
        }
    }

    /// What is known of `model`, else of the one the conversation runs on.
    fn described(&self, id: &str, model: Option<&str>) -> Option<Listed> {
        let running = || {
            self.with(id, |s| s.launch.as_ref()?.model.clone())
                .flatten()
        };
        let model = model.map(str::to_string).or_else(running)?;
        super::described(&self.config, &model)
    }

    /// Tells the Chat that the turn does not run at the effort it asked for:
    /// once, not at every turn that asks for the same.
    pub(crate) fn tell_effort(self: &Arc<Self>, id: &str, told: Option<String>) {
        let news = self.with(id, |s| {
            let news = told.is_some() && s.effort_told != told;
            s.effort_told.clone_from(&told);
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
