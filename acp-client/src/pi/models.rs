//! Pi names a model by two strings. Either can contain a slash, so keep
//! the pair it gave us and never split a pick.

use serde_json::{Value, json};

use crate::cache::AgentCache;

const LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

fn name(model: &Value) -> Option<String> {
    Some(format!(
        "{}/{}",
        model["provider"].as_str()?,
        model["id"].as_str()?
    ))
}

fn levels(model: &Value) -> Vec<&'static str> {
    let map = &model["thinkingLevelMap"];
    LEVELS
        .into_iter()
        .filter(|level| {
            model["reasoning"] == true
                && match map.get(*level) {
                    Some(value) => !value.is_null(),
                    None => !matches!(*level, "xhigh" | "max"),
                }
        })
        .collect()
}

#[derive(Default)]
pub(super) struct Models {
    list: Vec<Value>,
    current: String,
    thinking: String,
    reported: Option<Vec<&'static str>>,
    pub window: Option<u64>,
}

impl Models {
    pub fn read(&mut self, data: &Value) -> Result<(), &'static str> {
        let Some(list) = data["models"].as_array() else {
            return Err("pi did not return a model list.");
        };
        self.list = list.iter().filter(|m| name(m).is_some()).cloned().collect();
        if !list.is_empty() && self.list.is_empty() {
            return Err("pi did not name any of its models.");
        }
        Ok(())
    }

    pub fn signed_out(&self) -> bool {
        self.list.is_empty()
    }

    pub fn reported_levels(&mut self, data: &Value) {
        self.reported = data["levels"].as_array().map(|list| {
            LEVELS
                .into_iter()
                .filter(|level| list.iter().any(|choice| choice == *level))
                .collect()
        });
    }

    pub fn changed(&self, state: &Value) -> bool {
        name(&state["model"]).as_deref() != Some(self.current.as_str())
            || state["thinkingLevel"] != self.thinking
    }

    pub fn state(&mut self, state: &Value) {
        self.reported = None;
        self.current = name(&state["model"]).unwrap_or_default();
        self.thinking = state["thinkingLevel"].as_str().unwrap_or_default().into();
        self.window = state["model"]["contextWindow"].as_u64();
    }

    pub fn options(&self) -> Value {
        let choices: Vec<Value> = self
            .list
            .iter()
            .map(|model| {
                let id = name(model).unwrap_or_default();
                let label = model["name"].as_str().unwrap_or(&id);
                json!({"value": id, "name": label, "_meta": {"levels": levels(model)}})
            })
            .collect();
        let mut options = vec![json!({"id": "model", "category": "model", "type": "select",
            "name": "Model", "currentValue": self.current, "options": choices})];
        if let Some(mut effort) = thinking(&self.levels()) {
            effort["currentValue"] = json!(self.thinking);
            options.push(effort);
        }
        json!(options)
    }

    fn find(&self, id: &str) -> Option<&Value> {
        self.list
            .iter()
            .find(|model| name(model).as_deref() == Some(id))
    }

    fn levels(&self) -> Vec<&'static str> {
        self.reported
            .clone()
            .unwrap_or_else(|| self.find(&self.current).map(levels).unwrap_or_default())
    }

    pub fn pick(&self, params: &Value) -> Option<Value> {
        let value = params["value"].as_str()?;
        match params["configId"].as_str()? {
            "model" => {
                let model = self.find(value)?;
                Some(
                    json!({"type": "set_model", "provider": model["provider"], "modelId": model["id"]}),
                )
            }
            "thought_level" if self.levels().contains(&value) => {
                Some(json!({"type": "set_thinking_level", "level": value}))
            }
            _ => None,
        }
    }
}

fn thinking(levels: &[&str]) -> Option<Value> {
    let choices: Vec<Value> = levels
        .iter()
        .map(|level| json!({"value": level, "name": level}))
        .collect();
    (!choices.is_empty()).then(|| {
        json!({"id": "thought_level", "category": "thought_level",
        "type": "select", "name": "Thinking", "options": choices})
    })
}

/// Learn the other models without setting any of them in the probe.
/// An unvisited model has no known default.
pub(crate) fn learn(cache: &mut AgentCache) {
    let Some(models) = cache
        .config_options
        .iter()
        .find(|o| o["category"] == "model")
    else {
        return;
    };
    for model in models["options"].as_array().into_iter().flatten() {
        let Some(id) = model["value"].as_str() else {
            continue;
        };
        if models["currentValue"] == id {
            continue;
        }
        let levels: Vec<_> = model["_meta"]["levels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        cache
            .model_lists
            .insert(id.into(), thinking(&levels).into_iter().collect());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A slash in a provider name must not silently choose another provider.
    #[test]
    fn picks_use_the_listed_pair_and_only_the_levels_it_supports() {
        let mut models = Models::default();
        let model = json!({"id": "b/c", "provider": "a/b", "reasoning": true,
            "thinkingLevelMap": {"minimal": null, "max": "max"}});
        models.read(&json!({"models": [model]})).unwrap();
        models.state(&json!({"model": model, "thinkingLevel": "high"}));
        assert_eq!(models.levels(), ["off", "low", "medium", "high", "max"]);
        let picked = models.pick(&json!({"configId": "model", "value": "a/b/b/c"}));
        assert_eq!(
            picked,
            Some(json!({"type": "set_model", "provider": "a/b", "modelId": "b/c"}))
        );
        assert_eq!(
            models.pick(&json!({"configId": "thought_level", "value": "xhigh"})),
            None
        );
        assert!(levels(&json!({"reasoning": false})).is_empty());
    }
}
