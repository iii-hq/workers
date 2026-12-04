//! What a probe learned about an agent, kept in state under `SCOPE` with the
//! agent key as the state key. It takes in ACP replies and updates as they
//! come, and answers the agent's model, effort and mode options from them.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const SCOPE: &str = "acp_client_agent";

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeStatus {
    Ready,
    SignIn,
    Install,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AgentCaps {
    pub load_session: bool,
    pub resume: bool,
    pub close: bool,
    pub list: bool,
    pub prompt_image: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentInfo {
    pub name: String,
    pub title: Option<String>,
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelectOption {
    pub id: String,
    pub current: Option<String>,
    /// `(value, name)` pairs, groups flattened in order.
    pub values: Vec<(String, String)>,
}

/// The options a turn sets on the agent's session.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OptionKind {
    Model,
    Effort,
    Mode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentCache {
    pub fingerprint: String,
    pub status: ProbeStatus,
    pub detail: Option<String>,
    pub agent_info: Option<AgentInfo>,
    pub protocol_version: Option<u64>,
    pub caps: AgentCaps,
    /// Raw ACP `configOptions`.
    pub config_options: Vec<Value>,
    /// Raw `models`: `{availableModels, currentModelId}`.
    pub legacy_models: Option<Value>,
    /// Raw `modes`: `{availableModes, currentModeId}`.
    pub legacy_modes: Option<Value>,
    pub context_size: Option<u64>,
    pub auth_methods: Vec<Value>,
    pub probed_at_ms: u64,
}

/// Agents disagree on the case of some keys (`agy` sends both), so both are read.
fn field<'a>(v: &'a Value, camel: &str, snake: &str) -> Option<&'a Value> {
    v.get(camel)
        .or_else(|| v.get(snake))
        .filter(|v| !v.is_null())
}

fn text(v: &Value, camel: &str, snake: &str) -> Option<String> {
    field(v, camel, snake)
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// ACP advertises a session capability by the presence of its object.
fn advertised(v: Option<&Value>) -> bool {
    v.is_some_and(|v| v != &Value::Bool(false))
}

/// Option values, with grouped options (`{group, name, options}`) flattened.
fn flatten(options: &[Value], out: &mut Vec<(String, String)>) {
    for option in options {
        if let Some(group) = option.get("options").and_then(Value::as_array) {
            flatten(group, out);
        } else if let Some(value) = option.get("value").and_then(Value::as_str) {
            let name = option.get("name").and_then(Value::as_str).unwrap_or(value);
            out.push((value.to_string(), name.to_string()));
        }
    }
}

/// A legacy `models` or `modes` field read as a select; each key pair is (camel, snake).
fn legacy(
    raw: &Value,
    id: &str,
    available: (&str, &str),
    current: (&str, &str),
    item_id: (&str, &str),
) -> SelectOption {
    let values = field(raw, available.0, available.1)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let value = text(item, item_id.0, item_id.1)?;
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&value)
                .to_string();
            Some((value, name))
        })
        .collect();
    SelectOption {
        id: id.to_string(),
        current: text(raw, current.0, current.1),
        values,
    }
}

impl AgentCache {
    pub fn new(fingerprint: &str) -> AgentCache {
        AgentCache {
            fingerprint: fingerprint.to_string(),
            status: ProbeStatus::Ready,
            detail: None,
            agent_info: None,
            protocol_version: None,
            caps: AgentCaps::default(),
            config_options: Vec::new(),
            legacy_models: None,
            legacy_modes: None,
            context_size: None,
            auth_methods: Vec::new(),
            probed_at_ms: 0,
        }
    }

    pub fn absorb_initialize(&mut self, result: &Value) {
        self.protocol_version =
            field(result, "protocolVersion", "protocol_version").and_then(Value::as_u64);
        self.agent_info = field(result, "agentInfo", "agent_info").and_then(|info| {
            Some(AgentInfo {
                name: info.get("name")?.as_str()?.to_string(),
                title: info
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                version: info
                    .get("version")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            })
        });
        let none = Value::Null;
        let agent = field(result, "agentCapabilities", "agent_capabilities").unwrap_or(&none);
        let session = field(agent, "sessionCapabilities", "session_capabilities").unwrap_or(&none);
        let prompt = field(agent, "promptCapabilities", "prompt_capabilities").unwrap_or(&none);
        self.caps = AgentCaps {
            load_session: field(agent, "loadSession", "load_session") == Some(&Value::Bool(true)),
            resume: advertised(session.get("resume")),
            close: advertised(session.get("close")),
            list: advertised(session.get("list")),
            prompt_image: prompt.get("image") == Some(&Value::Bool(true)),
        };
        self.auth_methods = field(result, "authMethods", "auth_methods")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
    }

    /// A `session/new`, `session/load` or `session/resume` result. A field it
    /// leaves out keeps what is known.
    pub fn absorb_session(&mut self, result: &Value) {
        self.absorb_config_options(result);
        if let Some(models) = result.get("models").filter(|v| !v.is_null()) {
            self.legacy_models = Some(models.clone());
        }
        if let Some(modes) = result.get("modes").filter(|v| !v.is_null()) {
            self.legacy_modes = Some(modes.clone());
        }
    }

    /// One `session/update`'s `update`; kinds that say nothing about the
    /// agent's options or window are ignored.
    pub fn absorb_update(&mut self, update: &Value) {
        match field(update, "sessionUpdate", "session_update").and_then(Value::as_str) {
            Some("config_option_update") => self.absorb_config_options(update),
            Some("current_mode_update") => {
                if let Some(mode) = text(update, "currentModeId", "current_mode_id") {
                    self.set_current(OptionKind::Mode, &mode);
                }
            }
            Some("usage_update") => {
                if let Some(size) = update.get("size").and_then(Value::as_u64) {
                    self.context_size = Some(size);
                }
            }
            _ => {}
        }
    }

    pub fn model(&self) -> Option<SelectOption> {
        self.config_option("model").or_else(|| {
            let raw = self.legacy_models.as_ref()?;
            Some(legacy(
                raw,
                "models",
                ("availableModels", "available_models"),
                ("currentModelId", "current_model_id"),
                ("modelId", "model_id"),
            ))
        })
    }

    pub fn effort(&self) -> Option<SelectOption> {
        self.config_option("thought_level")
    }

    pub fn mode(&self) -> Option<SelectOption> {
        self.config_option("mode").or_else(|| {
            let raw = self.legacy_modes.as_ref()?;
            Some(legacy(
                raw,
                "modes",
                ("availableModes", "available_modes"),
                ("currentModeId", "current_mode_id"),
                ("id", "id"),
            ))
        })
    }

    /// Records `value` as the current one of `kind`, in the config option
    /// and in the legacy field alike.
    pub fn set_current(&mut self, kind: OptionKind, value: &str) {
        let (category, legacy) = match kind {
            OptionKind::Model => (
                "model",
                Some((
                    &mut self.legacy_models,
                    "currentModelId",
                    "current_model_id",
                )),
            ),
            OptionKind::Effort => ("thought_level", None),
            OptionKind::Mode => (
                "mode",
                Some((&mut self.legacy_modes, "currentModeId", "current_mode_id")),
            ),
        };
        if let Some((Some(Value::Object(raw)), camel, snake)) = legacy {
            raw.remove(snake);
            raw.insert(camel.into(), Value::String(value.into()));
        }
        if let Some(option) = self.option_mut(category) {
            option.remove("current_value");
            option.insert("currentValue".into(), Value::String(value.into()));
        }
    }

    /// True when `id` names one of the agent's config options, which are set
    /// with `session/set_config_option`.
    pub fn is_config_option(&self, id: &str) -> bool {
        self.config_options
            .iter()
            .any(|o| o.get("id").and_then(Value::as_str) == Some(id))
    }

    pub fn sign_in_detail(&self) -> String {
        let first = self.auth_methods.first();
        let nonempty = |key| {
            first
                .and_then(|m| m.get(key))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        };
        if let Some(description) = nonempty("description") {
            description.to_string()
        } else if let Some(name) = nonempty("name") {
            format!("Sign in: {name}")
        } else {
            "Sign in to the agent in a terminal".to_string()
        }
    }

    fn absorb_config_options(&mut self, v: &Value) {
        if let Some(options) = field(v, "configOptions", "config_options").and_then(Value::as_array)
        {
            self.config_options = options.clone();
        }
    }

    /// The option of `category`, else the one whose id is `category`.
    fn option_index(&self, category: &str) -> Option<usize> {
        let by = |key: &str| {
            self.config_options
                .iter()
                .position(|o| o.get(key).and_then(Value::as_str) == Some(category))
        };
        by("category").or_else(|| by("id"))
    }

    fn option_mut(&mut self, category: &str) -> Option<&mut Map<String, Value>> {
        let i = self.option_index(category)?;
        self.config_options[i].as_object_mut()
    }

    fn config_option(&self, category: &str) -> Option<SelectOption> {
        let option = &self.config_options[self.option_index(category)?];
        let mut values = Vec::new();
        flatten(
            option
                .get("options")
                .and_then(Value::as_array)
                .map_or(&[], Vec::as_slice),
            &mut values,
        );
        Some(SelectOption {
            id: option
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or(category)
                .to_string(),
            current: text(option, "currentValue", "current_value"),
            values,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pairs(values: &[(&str, &str)]) -> Vec<(String, String)> {
        values
            .iter()
            .map(|(v, n)| (v.to_string(), n.to_string()))
            .collect()
    }

    fn select(id: &str, category: &str, current: &str, options: Value) -> Value {
        json!({"id": id, "name": id, "category": category, "type": "select", "currentValue": current, "options": options})
    }

    #[test]
    fn initialize_reads_agent_info_caps_and_auth_in_either_case() {
        let mut camel = AgentCache::new("fp");
        camel.absorb_initialize(&json!({
            "protocolVersion": 1,
            "agentInfo": {"name": "OpenCode", "title": "Open Code", "version": "1.15.5"},
            "agentCapabilities": {
                "loadSession": true,
                "promptCapabilities": {"image": true},
                "sessionCapabilities": {"resume": {}},
            },
            "authMethods": [{"id": "login", "name": "Login"}],
        }));
        assert_eq!(camel.protocol_version, Some(1));
        assert_eq!(
            camel.agent_info,
            Some(AgentInfo {
                name: "OpenCode".into(),
                title: Some("Open Code".into()),
                version: Some("1.15.5".into()),
            })
        );
        assert_eq!(
            camel.caps,
            AgentCaps {
                load_session: true,
                resume: true,
                close: false,
                list: false,
                prompt_image: true
            }
        );
        assert_eq!(
            camel.auth_methods,
            vec![json!({"id": "login", "name": "Login"})]
        );

        let mut snake = AgentCache::new("fp");
        snake.absorb_initialize(&json!({
            "protocol_version": 1,
            "agent_info": {"name": "Antigravity ACP Server", "version": "1.5.22"},
            "agent_capabilities": {
                "load_session": true,
                "prompt_capabilities": {"image": false},
                "session_capabilities": {"close": {}},
            },
            "auth_methods": [],
        }));
        assert_eq!(snake.protocol_version, Some(1));
        assert_eq!(
            snake.agent_info.as_ref().map(|i| i.name.as_str()),
            Some("Antigravity ACP Server")
        );
        assert_eq!(
            snake.agent_info.as_ref().and_then(|i| i.title.clone()),
            None
        );
        assert_eq!(
            snake.caps,
            AgentCaps {
                load_session: true,
                resume: false,
                close: true,
                list: false,
                prompt_image: false
            }
        );
    }

    #[test]
    fn session_new_keeps_config_options_and_the_legacy_fields() {
        let mut cache = AgentCache::new("fp");
        let options = vec![select(
            "model",
            "model",
            "m1",
            json!([{"value": "m1", "name": "One"}]),
        )];
        let models =
            json!({"availableModels": [{"modelId": "m1", "name": "One"}], "currentModelId": "m1"});
        let modes = json!({"availableModes": [{"id": "default", "name": "Default"}], "currentModeId": "default"});
        cache.absorb_session(&json!({
            "sessionId": "s1",
            "configOptions": options,
            "models": models,
            "modes": modes,
        }));
        assert_eq!(cache.config_options, options);
        assert_eq!(cache.legacy_models, Some(models));
        assert_eq!(cache.legacy_modes, Some(modes.clone()));
        assert_eq!(
            cache.mode(),
            Some(SelectOption {
                id: "modes".into(),
                current: Some("default".into()),
                values: pairs(&[("default", "Default")])
            })
        );

        // A load result that leaves the options out keeps them.
        cache.absorb_session(&json!({}));
        assert_eq!(cache.config_options, options);
        assert_eq!(cache.legacy_modes, Some(modes));
    }

    #[test]
    fn grouped_select_options_are_flattened() {
        let mut cache = AgentCache::new("fp");
        cache.absorb_session(&json!({"configOptions": [select("model", "model", "b", json!([
            {"group": "anthropic", "name": "Anthropic", "options": [{"value": "a", "name": "A"}, {"value": "b", "name": "B"}]},
            {"group": "google", "name": "Google", "options": [{"value": "c"}]},
        ]))]}));
        assert_eq!(
            cache.model(),
            Some(SelectOption {
                id: "model".into(),
                current: Some("b".into()),
                values: pairs(&[("a", "A"), ("b", "B"), ("c", "c")]),
            })
        );
    }

    #[test]
    fn model_falls_back_to_legacy_models_when_no_option_has_category_model() {
        let mut cache = AgentCache::new("fp");
        cache.absorb_session(&json!({
            "configOptions": [select("thought_level", "thought_level", "low", json!([{"value": "low", "name": "Low"}]))],
            "models": {"availableModels": [{"modelId": "m1", "name": "One"}, {"modelId": "m2", "name": "Two"}], "currentModelId": "m2"},
        }));
        assert_eq!(
            cache.model(),
            Some(SelectOption {
                id: "models".into(),
                current: Some("m2".into()),
                values: pairs(&[("m1", "One"), ("m2", "Two")])
            })
        );
        assert_eq!(cache.effort().map(|e| e.id), Some("thought_level".into()));

        // An option with id "model" and no category is the model option.
        let mut by_id = AgentCache::new("fp");
        by_id.absorb_session(&json!({"configOptions": [select("model", "other", "x", json!([{"value": "x", "name": "X"}]))]}));
        assert_eq!(by_id.model().map(|m| m.id), Some("model".into()));
        assert_eq!(by_id.effort(), None);
        assert_eq!(by_id.mode(), None);
    }

    #[test]
    fn updates_replace_options_mode_and_context_size() {
        let mut cache = AgentCache::new("fp");
        cache.absorb_session(&json!({
            "configOptions": [select("mode", "mode", "default", json!([{"value": "default", "name": "Default"}, {"value": "auto", "name": "Auto"}]))],
            "modes": {"availableModes": [{"id": "default", "name": "Default"}, {"id": "auto", "name": "Auto"}], "currentModeId": "default"},
        }));

        cache.absorb_update(
            &json!({"sessionUpdate": "current_mode_update", "currentModeId": "auto"}),
        );
        assert_eq!(cache.mode().and_then(|m| m.current), Some("auto".into()));
        assert_eq!(
            cache.legacy_modes.as_ref().unwrap()["currentModeId"],
            "auto"
        );

        let replaced = vec![select(
            "model",
            "model",
            "m9",
            json!([{"value": "m9", "name": "Nine"}]),
        )];
        cache.absorb_update(
            &json!({"sessionUpdate": "config_option_update", "configOptions": replaced}),
        );
        assert_eq!(cache.config_options, replaced);

        cache.absorb_update(&json!({"sessionUpdate": "usage_update", "used": 10, "size": 200000}));
        assert_eq!(cache.context_size, Some(200000));

        // Kinds the cache does not know change nothing.
        let before = cache.clone();
        cache.absorb_update(
            &json!({"sessionUpdate": "available_commands_update", "availableCommands": []}),
        );
        cache.absorb_update(&json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "hi"}}));
        assert_eq!(cache, before);
    }

    #[test]
    fn set_current_moves_the_option_or_the_legacy_field() {
        let mut cache = AgentCache::new("fp");
        cache.absorb_session(&json!({
            "configOptions": [select("effort", "thought_level", "low", json!([{"value": "low"}, {"value": "high"}]))],
            "models": {"availableModels": [{"modelId": "m1"}, {"modelId": "m2"}], "current_model_id": "m1"},
        }));
        cache.set_current(OptionKind::Model, "m2");
        cache.set_current(OptionKind::Effort, "high");
        assert_eq!(cache.model().and_then(|m| m.current), Some("m2".into()));
        assert_eq!(cache.effort().and_then(|e| e.current), Some("high".into()));
        assert!(cache.is_config_option("effort"));
        assert!(!cache.is_config_option("thought_level"));
        assert!(!cache.is_config_option("models"));
        // No mode at all: nothing to move.
        cache.set_current(OptionKind::Mode, "auto");
        assert_eq!(cache.mode(), None);
    }

    #[test]
    fn sign_in_detail_uses_the_first_auth_methods_description() {
        let mut cache = AgentCache::new("fp");
        assert_eq!(cache.sign_in_detail(), "Sign in to the agent in a terminal");
        cache.auth_methods = vec![json!({"id": "login", "name": "Login with opencode"})];
        assert_eq!(cache.sign_in_detail(), "Sign in: Login with opencode");
        cache.auth_methods = vec![
            json!({"id": "login", "name": "Login with opencode", "description": "Run `opencode auth login` in the terminal"}),
            json!({"id": "key", "name": "API key", "description": "Use a key"}),
        ];
        assert_eq!(
            cache.sign_in_detail(),
            "Run `opencode auth login` in the terminal"
        );
    }

    #[test]
    fn the_status_serializes_snake_case() {
        assert_eq!(
            serde_json::to_value(ProbeStatus::SignIn).unwrap(),
            json!("sign_in")
        );
        let cache = AgentCache::new("fp");
        let back: AgentCache =
            serde_json::from_value(serde_json::to_value(&cache).unwrap()).unwrap();
        assert_eq!(back, cache);
    }
}
