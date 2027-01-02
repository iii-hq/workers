//! What a chat runs with: its model, effort, speed and permission mode, as
//! the options of its ACP session, under the ids Codex's adapter gives them,
//! and as what `turn/start` is told.

use serde_json::{Map, Value, json};

use super::models::Model;
use super::modes::Modes;

const STANDARD: &str = "off";

#[derive(Debug, Clone, PartialEq)]
pub struct Picks {
    mode: String,
    /// The model's id, or the name Codex runs it by when it lists no such one.
    model: String,
    effort: Option<String>,
    /// Codex's id of the speed; `None` is the standard one.
    speed: Option<String>,
}

impl Picks {
    /// What the thread Codex just `opened` runs with, in the mode it `starts`.
    pub fn new(opened: &Value, starts: &str, models: &[Model]) -> Picks {
        let name = opened["model"].as_str().unwrap_or_default();
        let known = models.iter().find(|m| m.model == name || m.id() == name);
        let mut picks = Picks {
            mode: starts.into(),
            model: known.map_or(name, Model::id).into(),
            effort: opened["reasoningEffort"].as_str().map(str::to_string),
            speed: opened["serviceTier"].as_str().map(canonical),
        };
        picks.fit(models);
        picks
    }

    /// The session's options.
    pub fn options(&self, modes: &Modes, models: &[Model]) -> Value {
        let mut options = vec![modes.option(&self.mode)];
        let mut rows: Vec<Value> = (models.iter())
            .map(|m| choice(m.id(), &short(&m.display_name), &m.description))
            .collect();
        let current = self.current(models);
        if current.is_none() && !self.model.is_empty() {
            rows.insert(0, choice(&self.model, &short(&self.model), ""));
        }
        if !rows.is_empty() {
            options.push(select(
                "model",
                "Model",
                "Model Codex uses for the session",
                "model",
                &self.model,
                rows,
            ));
        }
        let Some(current) = current else {
            return json!(options);
        };
        let efforts = (current.efforts.iter()).map(|e| {
            choice(
                &e.reasoning_effort,
                &capital(&e.reasoning_effort),
                &e.description,
            )
        });
        let efforts: Vec<Value> = efforts.collect();
        if let Some(effort) = self.effort.as_deref().filter(|_| !efforts.is_empty()) {
            options.push(select(
                "reasoning_effort",
                "Reasoning effort",
                "How much reasoning effort the model should use",
                "thought_level",
                effort,
                efforts,
            ));
        }
        if !current.speeds.is_empty() {
            let mut rows = vec![choice(STANDARD, "Standard", "Default speed, normal usage")];
            let speeds = current.speeds.iter();
            rows.extend(speeds.map(|s| choice(told(&s.id), &s.name, &s.description)));
            let now = self.speed.as_deref().map_or(STANDARD, told);
            options.push(select(
                "fast-mode",
                "Speed",
                "How fast the model answers",
                "speed",
                now,
                rows,
            ));
        }
        json!(options)
    }

    /// Picks `value` for the option `id`, from the next message on.
    pub fn set(
        &mut self,
        id: &str,
        value: &Value,
        modes: &Modes,
        models: &[Model],
    ) -> Result<(), String> {
        let value = value.as_str().unwrap_or_default();
        let unknown = || Err(format!("Codex has no {id} \"{value}\"."));
        let current = self.current(models);
        match id {
            "mode" => match modes.find(value) {
                Some(_) => self.mode = value.into(),
                None => return unknown(),
            },
            "model" => match models.iter().find(|m| m.id() == value) {
                Some(_) => self.model = value.into(),
                None if value == self.model => {}
                None => return unknown(),
            },
            "reasoning_effort" => {
                let mut known = current.into_iter().flat_map(|m| &m.efforts);
                if !known.any(|effort| effort.reasoning_effort == value) {
                    return unknown();
                }
                self.effort = Some(value.into());
            }
            "fast-mode" if value == STANDARD => self.speed = None,
            "fast-mode" => {
                let mut known = current.into_iter().flat_map(|m| &m.speeds);
                match known.find(|speed| told(&speed.id) == value) {
                    Some(speed) => self.speed = Some(speed.id.clone()),
                    None => return unknown(),
                }
            }
            _ => return Err(format!("Codex has no option \"{id}\".")),
        }
        self.fit(models);
        Ok(())
    }

    /// What `turn/start` is told, each time in full: whatever the thread was
    /// opened with, or an earlier turn left, never decides.
    pub fn turn(&self, modes: &Modes, models: &[Model]) -> Map<String, Value> {
        let mode = modes.find(&self.mode).map(|mode| mode.settings.clone());
        let mut told = match mode {
            Some(Value::Object(settings)) => settings,
            _ => Map::new(),
        };
        let current = self.current(models);
        let model = current.map_or(self.model.as_str(), |m| m.model.as_str());
        if !model.is_empty() {
            told.insert("model".into(), json!(model));
        }
        if let Some(effort) = &self.effort {
            told.insert("effort".into(), json!(effort));
        }
        // `null` is the standard speed.
        told.insert("serviceTier".into(), json!(self.speed));
        told
    }

    fn current<'a>(&self, models: &'a [Model]) -> Option<&'a Model> {
        models.iter().find(|model| model.id() == self.model)
    }

    /// The effort and the speed the model has: one it lacks gives way to its
    /// own default. A model nobody lists keeps what Codex said.
    fn fit(&mut self, models: &[Model]) {
        let Some(model) = self.current(models) else {
            return;
        };
        let has = |effort: &String| model.efforts.iter().any(|e| e.reasoning_effort == *effort);
        let kept = self.effort.take().filter(has);
        self.effort = kept.or_else(|| model.default_reasoning_effort.clone().filter(has));
        let speed = self.speed.take();
        self.speed = speed.filter(|speed| model.speeds.iter().any(|s| told(&s.id) == told(speed)));
    }
}

pub(crate) fn choice(value: &str, name: &str, description: &str) -> Value {
    json!({"value": value, "name": name, "description": description})
}

pub(crate) fn select(
    id: &str,
    name: &str,
    description: &str,
    category: &str,
    current: &str,
    options: Vec<Value>,
) -> Value {
    json!({
        "configId": id,
        "name": name,
        "description": description,
        "category": category,
        "type": "select",
        "currentValue": current,
        "options": options,
    })
}

/// Codex's `priority` is called Fast everywhere else; a stored pick says so.
fn told(speed: &str) -> &str {
    match speed {
        "priority" => "fast",
        speed => speed,
    }
}

fn canonical(speed: &str) -> String {
    match speed {
        "fast" => "priority".into(),
        speed => speed.into(),
    }
}

/// The model's name without the `GPT-` in front, in words, as the adapter
/// writes it; another maker's model keeps its name.
fn short(name: &str) -> String {
    let is_gpt = name
        .get(..4)
        .is_some_and(|start| start.eq_ignore_ascii_case("gpt-"));
    if !is_gpt {
        return name.to_string();
    }
    let words = name[4..].split(['-', '/']).filter(|word| !word.is_empty());
    words.map(capital).collect::<Vec<_>>().join(" ")
}

fn capital(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modes() -> Modes {
        Modes::read(&Value::Null, &[], &Value::Null, "")
    }

    fn models() -> Vec<Model> {
        let effort = |name: &str| json!({"reasoningEffort": name});
        let rows = json!([
            {"id": "big-id", "model": "big", "displayName": "GPT-Made-Up",
                "supportedReasoningEfforts": [effort("low"), effort("ultra")],
                "defaultReasoningEffort": "low",
                "serviceTiers": [{"id": "priority", "name": "Fast"}, {"id": "ultrafast", "name": "Ultrafast"}]},
            {"model": "small", "displayName": "Small one",
                "supportedReasoningEfforts": [effort("low")], "defaultReasoningEffort": "low"},
        ]);
        serde_json::from_value(rows).unwrap()
    }

    fn option<'a>(options: &'a Value, id: &str) -> Option<&'a Value> {
        options.as_array()?.iter().find(|o| o["configId"] == id)
    }

    fn picked(options: &Value, id: &str) -> Value {
        option(options, id).map_or(Value::Null, |o| o["currentValue"].clone())
    }

    #[test]
    fn a_thread_shows_what_codex_opened_it_with() {
        let opened = json!({"model": "big", "reasoningEffort": "ultra", "serviceTier": "fast"});
        let picks = Picks::new(&opened, "agent", &models());
        let options = picks.options(&modes(), &models());
        assert_eq!(picked(&options, "mode"), "agent");
        assert_eq!(picked(&options, "model"), "big-id");
        assert_eq!(picked(&options, "reasoning_effort"), "ultra");
        assert_eq!(picked(&options, "fast-mode"), "fast");
        let names = &option(&options, "model").unwrap()["options"];
        assert_eq!(
            (&names[0]["name"], &names[1]["name"]),
            (&json!("Made Up"), &json!("Small one"))
        );
        let turn = picks.turn(&modes(), &models());
        assert_eq!(turn["model"], "big");
        assert_eq!(turn["effort"], "ultra");
        assert_eq!(turn["serviceTier"], "priority");
        assert_eq!(turn["approvalsReviewer"], "auto_review");
    }

    #[test]
    fn another_model_keeps_only_the_effort_and_speed_it_has() {
        let opened = json!({"model": "big", "reasoningEffort": "ultra", "serviceTier": "priority"});
        let mut picks = Picks::new(&opened, "agent", &models());
        let mut set = |id: &str, value: &str| picks.set(id, &json!(value), &modes(), &models());
        set("model", "small").unwrap();
        assert!(set("reasoning_effort", "ultra").is_err());
        assert!(set("fast-mode", "fast").is_err());
        assert!(set("mode", "made-up").is_err());
        assert!(set("made-up", "x").is_err());
        set("mode", "read-only").unwrap();
        let turn = picks.turn(&modes(), &models());
        assert_eq!(
            (&turn["model"], &turn["effort"]),
            (&json!("small"), &json!("low"))
        );
        assert_eq!(turn["serviceTier"], Value::Null);
        assert_eq!(turn["sandboxPolicy"]["type"], "readOnly");
        assert_eq!(
            option(&picks.options(&modes(), &models()), "fast-mode"),
            None
        );
    }

    #[test]
    fn a_model_nobody_lists_stays_with_what_codex_said() {
        let opened = json!({"model": "own", "reasoningEffort": "galactic", "serviceTier": null});
        let mut picks = Picks::new(&opened, "agent", &models());
        let options = picks.options(&modes(), &models());
        assert_eq!(picked(&options, "model"), "own");
        assert_eq!(
            option(&options, "model").unwrap()["options"][0]["value"],
            "own"
        );
        assert_eq!(option(&options, "reasoning_effort"), None);
        picks
            .set("model", &json!("own"), &modes(), &models())
            .unwrap();
        let turn = picks.turn(&modes(), &models());
        assert_eq!(
            (&turn["model"], &turn["effort"]),
            (&json!("own"), &json!("galactic"))
        );
    }
}
