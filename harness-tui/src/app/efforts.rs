//! The reasoning effort: which levels the chat's model has, the picker for
//! them and what a message sends. The levels are each model's own, so the list
//! comes from its row; the shared words stand in where a row says nothing.
use super::*;

/// The words `harness::send` takes as `thinking_level`.
const SHARED: [&str; 6] = ["off", "minimal", "low", "medium", "high", "xhigh"];
const DEFAULT: &str = "default";

fn item(value: &str, detail: &str) -> PickItem {
    PickItem {
        label: value.to_string(),
        detail: detail.to_string(),
        value: value.to_string(),
    }
}

/// Default, then every level `model` lists, in its order and words.
fn choices(model: Option<&ModelInfo>) -> Vec<PickItem> {
    let mut items = vec![item(DEFAULT, "the provider decides")];
    let Some(row) = model.and_then(|model| model.option_descriptors.as_deref()) else {
        items.extend(SHARED.map(|level| item(level, "")));
        return items;
    };
    let listed = (row.iter())
        .find(|option| option["role"] == "reasoning")
        .and_then(|option| option["options"].as_array());
    for level in listed.into_iter().flatten() {
        let Some(id) = level["id"].as_str().filter(|id| *id != DEFAULT) else {
            continue;
        };
        let text = level["description"].as_str().unwrap_or_default();
        let detail = match level["isDefault"].as_bool() {
            Some(true) if text.is_empty() => "the model's default".to_string(),
            Some(true) => format!("{text} (the model's default)"),
            _ => text.to_string(),
        };
        items.push(item(id, &detail));
    }
    items
}

fn has(model: Option<&ModelInfo>, level: &str) -> bool {
    choices(model).iter().any(|choice| choice.value == level)
}

/// Writes the effort of a message into its `options`: the exact word for its
/// provider, and the shared one where there is one.
pub(super) fn send(options: &mut Value, effort: Option<&str>, provider: Option<&str>) {
    let Some(level) = effort else { return };
    if level == DEFAULT {
        options["provider_options"] = json!({});
        return;
    }
    if SHARED.contains(&level) {
        options["thinking_level"] = json!(level);
    }
    if let Some(provider) = provider.filter(|_| level != "off") {
        options["provider_options"] = json!({ provider: { "reasoning_effort": level } });
    }
}

impl App {
    /// The row of the model picked, else of the one the conversation is on.
    pub(super) fn listed_model(&self) -> Option<&ModelInfo> {
        let key = self
            .model
            .as_deref()
            .or_else(|| self.current_meta().and_then(SessionMeta::model_key))?;
        let models = &self.connection.catalog.models;
        models.iter().find(|model| model.key() == key)
    }

    /// The model whose levels are shown: one nobody picked is the agent
    /// profile's own, else the default one, as in a message.
    fn effort_model(&self) -> Option<&ModelInfo> {
        let on_one = self.current_meta().and_then(SessionMeta::model_key);
        if self.model.is_some() || on_one.is_some() {
            return self.listed_model();
        }
        if let Some(named) = self.agent_info().and_then(|agent| agent.model.as_deref()) {
            return self.model_named(named);
        }
        let (provider, id) = self.default_model()?;
        let mut models = self.connection.catalog.models.iter();
        models.find(|model| model.provider == provider && model.id == id)
    }

    /// The provider of the agent profile's own model.
    pub(super) fn agent_provider(&self) -> Option<String> {
        let named = self.agent_info()?.model.as_deref()?;
        if let Some((provider, _)) = named.split_once("::") {
            return Some(provider.to_string());
        }
        Some(self.model_named(named)?.provider.clone())
    }

    /// The row of a model written with its provider or without.
    fn model_named(&self, name: &str) -> Option<&ModelInfo> {
        let mut models = self.connection.catalog.models.iter();
        models.find(|model| model.key() == name || model.id == name)
    }

    pub(super) fn open_efforts(&mut self) {
        let items = choices(self.effort_model());
        self.popup = Some(Popup::Picker(Picker::new(
            "Reasoning effort",
            Purpose::Effort,
            items,
        )));
    }

    /// `:effort high`; a word the model does not have opens the list.
    pub(super) fn name_effort(&mut self, level: &str) {
        if has(self.effort_model(), level) {
            self.choose(Purpose::Effort, level.to_string());
        } else {
            self.open_efforts();
        }
    }

    /// Takes the picked model. An effort it does not have goes to its default.
    pub(super) fn use_model(&mut self, key: String) {
        let told = format!("Model: {}", short_model(&key));
        self.model = Some(key);
        let gone = self.fit_effort();
        self.notify(format!("{told}{gone}"), Tone::Info);
    }

    /// Takes back an effort the model does not have, and says so. Empty when
    /// it stays, as with a model whose row is not here (yet), and in a side
    /// chat, which runs at its parent's.
    pub(super) fn fit_effort(&mut self) -> String {
        let aside = self.current_meta().and_then(SessionMeta::side_parent);
        let model = self.effort_model().filter(|_| aside.is_none());
        let gone = (self.effort.clone()).filter(|level| model.is_some() && !has(model, level));
        let Some(level) = gone else {
            return String::new();
        };
        self.effort = Some(DEFAULT.to_string());
        format!(". It has no effort \"{level}\": at its default")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(row: Value) -> ModelInfo {
        let mut all = json!({ "id": "m", "provider": "p" });
        for (key, value) in row.as_object().unwrap() {
            all[key] = value.clone();
        }
        serde_json::from_value(all).unwrap()
    }

    // `warp` is a level nobody knows. Prevents: a list of levels here, which
    // hides each new one until a release.
    #[test]
    fn the_picker_has_every_level_the_model_lists() {
        let model = model(json!({ "option_descriptors": [
            { "id": "fastMode", "type": "boolean" },
            { "id": "effort", "type": "select", "role": "reasoning", "options": [
                { "id": "low", "label": "Low", "isDefault": true },
                { "id": "warp", "label": "Warp", "description": "Goes on by itself" },
            ] },
        ] }));
        let shown: Vec<_> = choices(Some(&model))
            .into_iter()
            .map(|choice| (choice.value, choice.detail))
            .collect();
        let want = [
            ("default", "the provider decides"),
            ("low", "the model's default"),
            ("warp", "Goes on by itself"),
        ];
        assert_eq!(shown, want.map(|(a, b)| (a.to_string(), b.to_string())));
        assert!(has(Some(&model), "warp") && !has(Some(&model), "high"));
        // An older router's row says nothing; an empty list says there are none.
        assert!(has(None, "high") && !has(None, "warp"));
        assert!(has(Some(&self::model(json!({}))), "high"));
        assert_eq!(
            choices(Some(&self::model(json!({ "option_descriptors": [] })))).len(),
            1
        );
    }

    // Prevents: "max" shown in the header and sent to nobody, or to a model without it.
    #[tokio::test]
    async fn an_agent_profile_with_its_own_model_decides_which_efforts_there_are() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let engine = Engine::offline(tx.clone());
        let writer = drafts::Writer::spawn(engine.clone());
        let config = Config {
            cwd: "/work".into(),
            session: None,
            model: None,
            agent: "own".into(),
            vim: true,
        };
        let mut app = App::new(engine, tx, &config, &writer);
        app.agents = serde_json::from_value(json!([
            { "id": "own", "model": "p::m" }, { "id": "bare", "model": "m" }, { "id": "default" },
        ]))
        .unwrap();
        app.effort = Some("warp".to_string());
        // Nothing is known about the model yet, so nothing is taken back.
        assert_eq!(app.fit_effort(), "");
        let levels =
            |id: &str| json!([{ "id": "effort", "role": "reasoning", "options": [{ "id": id }] }]);
        app.connection.catalog.models =
            vec![model(json!({ "option_descriptors": levels("warp") }))];
        assert_eq!(app.fit_effort(), "");
        assert_eq!(app.agent_provider().as_deref(), Some("p"));
        app.agent = "bare".to_string();
        assert_eq!(app.agent_provider().as_deref(), Some("p"));
        app.agent = "default".to_string();
        assert_eq!(app.agent_provider(), None);

        app.agent = "own".to_string();
        app.connection.catalog.models = vec![model(json!({ "option_descriptors": levels("low") }))];
        assert!(app.fit_effort().contains("no effort \"warp\""));
        assert_eq!(app.effort.as_deref(), Some("default"));
    }

    #[test]
    fn a_level_without_a_shared_word_goes_to_the_provider_alone() {
        for (level, want) in [
            (None, json!({})),
            (Some("default"), json!({ "provider_options": {} })),
            (Some("off"), json!({ "thinking_level": "off" })),
            (
                Some("high"),
                json!({ "thinking_level": "high", "provider_options": { "p": { "reasoning_effort": "high" } } }),
            ),
            (
                Some("warp"),
                json!({ "provider_options": { "p": { "reasoning_effort": "warp" } } }),
            ),
        ] {
            let mut options = json!({});
            send(&mut options, level, Some("p"));
            assert_eq!(options, want, "{level:?}");
        }
    }
}
