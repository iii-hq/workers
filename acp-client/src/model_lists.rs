//! What an agent lists for each of its models. An agent tells the options of
//! the model its session is in, and another model can have other effort
//! levels, or options of its own (Codex's `fast-mode`). So each list the agent
//! sends is kept under the model it came with, and a model nobody opened yet
//! has only the options that do not depend on the model.

use std::collections::HashSet;
use std::time::Duration;

use serde_json::Value;
use tokio::time::timeout;

use crate::builtin::{CODEX_ACP, package_name};
use crate::cache::{AgentCache, ProbeStatus, field, is_mode, option_at, option_choices};
use crate::cursor::GROK_BUILD;
use crate::options::OptionValue;
use crate::process::AgentProcess;
use crate::wire;

/// The categories, beside the effort's, of options a model may not have:
/// ACP's `model_config`, and `speed`, which Codex's adapter gives `fast-mode`.
const MODEL_CATEGORIES: [&str; 2] = ["model_config", "speed"];

/// True when the raw `option` can have `value`.
fn takes(option: &Value, value: &Value) -> bool {
    match value.as_str() {
        Some(text) => option_choices(option).iter().any(|c| c.value == text),
        None => option["type"] == "boolean" && value.is_boolean(),
    }
}

impl AgentCache {
    /// Keeps the options just listed under the model they came with. `start`:
    /// they are a new session's, so their values are what the agent starts
    /// with. Any other list has the values of the chat it came from, which are
    /// not another chat's default: the ones known before stay.
    pub(crate) fn learn_model(&mut self, start: bool) {
        // Its model is told beside such a list, and only as a session opens.
        let unnamed = option_at(&self.config_options, "model").is_none();
        if !start && unnamed && self.legacy_models.is_some() {
            return;
        }
        let model = self.model().and_then(|m| m.current).unwrap_or_default();
        let options = self.config_options.clone();
        self.keep_list(model, &options, start);
    }

    /// Keeps the options of a set's `answer` under the model it names, with
    /// its values as the agent's own; what the agent is in stays as it was.
    pub(crate) fn learn_answer(&mut self, answer: &Value) {
        let options = field(answer, "configOptions", "config_options").and_then(Value::as_array);
        let Some(options) = options else { return };
        let model = option_at(options, "model")
            .and_then(|i| field(&options[i], "currentValue", "current_value"))
            .and_then(Value::as_str);
        if let Some(model) = model {
            self.keep_list(model.to_string(), options, true);
        }
    }

    fn keep_list(&mut self, model: String, options: &[Value], start: bool) {
        let itself = option_at(options, "model");
        let mut list: Vec<Value> = (options.iter().enumerate())
            .filter(|(i, _)| Some(*i) != itself)
            .map(|(_, option)| option.clone())
            .collect();
        if !start {
            let before = self.model_lists.get(&model);
            for option in &mut list {
                let known = before
                    .and_then(|list| list.iter().find(|o| o["id"] == option["id"]))
                    .and_then(|o| field(o, "currentValue", "current_value"))
                    .filter(|value| takes(option, value))
                    .cloned();
                let Some(raw) = option.as_object_mut() else {
                    continue;
                };
                raw.remove("currentValue");
                raw.remove("current_value");
                if let Some(value) = known {
                    raw.insert("currentValue".into(), value);
                }
            }
        }
        let offered = self.model().map(|m| m.values).unwrap_or_default();
        let offered: HashSet<&String> = offered.iter().map(|(value, _)| value).collect();
        self.model_lists
            .retain(|id, _| *id == model || offered.contains(id));
        self.model_lists.insert(model, list);
    }

    /// Keeps the window of each of these models: a turn's, or those of a list
    /// that tells them all.
    pub(crate) fn learn_windows(&mut self, told: impl IntoIterator<Item = (String, u64)>) {
        self.windows.extend(told);
    }

    /// The window of `model`, where one was learned; else what the probe
    /// measured, which is that of the current model only.
    pub(crate) fn window_of(&self, model: &str) -> Option<u64> {
        let current = || self.model().and_then(|m| m.current);
        let probed = || {
            self.context_size
                .filter(|_| current().as_deref() == Some(model))
        };
        self.windows.get(model).copied().or_else(probed)
    }

    /// Takes over from `old` the lists of models this cache has none for, as
    /// long as the agent is the same version and still offers them. Where it
    /// is signed out or failed it says neither, so all stay for the next probe.
    pub(crate) fn keep_model_lists(&mut self, old: &AgentCache) {
        // What this one learned or measured itself counts: an update of the
        // agent can change a model's window.
        let measured = self.context_size.and(self.model());
        let measured = measured.and_then(|m| m.current);
        for (model, window) in &old.windows {
            if Some(model) != measured.as_ref() {
                self.windows.entry(model.clone()).or_insert(*window);
            }
        }
        let of = old.lists_of.as_ref().or(old.agent_info.as_ref());
        if self.status != ProbeStatus::Ready {
            self.model_lists = old.model_lists.clone();
            self.lists_of = of.cloned();
            return;
        }
        if self.agent_info.as_ref() != of {
            return;
        }
        for (model, _) in self.model().map(|m| m.values).unwrap_or_default() {
            if let Some(list) = old.model_lists.get(&model) {
                self.model_lists.entry(model).or_insert(list.clone());
            }
        }
    }

    /// A cache with the options of `model` alone, as far as they are known.
    pub(crate) fn in_model(&self, model: &str) -> AgentCache {
        let current = self.model().and_then(|m| m.current);
        let config_options = match self.model_lists.get(model) {
            Some(list) => list.clone(),
            // A cache stored before the lists were kept.
            None if current.as_deref() == Some(model) => self.config_options.clone(),
            None => self.shared_options(),
        };
        AgentCache {
            config_options,
            protocol_version: self.protocol_version,
            legacy_modes: self.legacy_modes.clone(),
            ..AgentCache::new("")
        }
    }

    /// What the chat option `id` is in `model` where nobody picked it, as a new
    /// session or the probe said; for one that holds for any model, in any. The
    /// value of the shared list can be one chat's pick: it counts only while no
    /// model's list has the option (a cache stored before those, legacy modes).
    pub(crate) fn default_of(&self, model: &str, id: &str) -> Option<OptionValue> {
        let has = |options: &[Value]| options.iter().any(|o| o["id"] == id);
        let starts = |list: &Vec<Value>| {
            let option = list.iter().find(|o| o["id"] == id)?;
            let value = field(option, "currentValue", "current_value")?;
            serde_json::from_value(value.clone()).ok()
        };
        let of_model = has(&self.config_options) && !has(&self.shared_options());
        if let Some(value) = self.model_lists.get(model).and_then(starts) {
            return Some(value);
        }
        if self.model_lists.values().any(|list| has(list)) {
            let mut lists = self.model_lists.values().filter(|_| !of_model);
            return lists.find_map(starts);
        }
        let options = self.in_model(model).chat_options().into_iter();
        options.filter(|o| o.id == id).find_map(|o| o.current)
    }

    /// What a reset puts the chat option `id` to: a `mode` to the one the
    /// options view shows, never to another; any other to its default in
    /// `model`, else also to what is shown.
    pub(crate) fn reset_value(&self, model: &str, id: &str, mode: bool) -> Option<OptionValue> {
        let shown = self.chat_options().into_iter().find(|o| o.id == id);
        let default = (!mode).then(|| self.default_of(model, id)).flatten();
        default.or_else(|| shown?.current)
    }

    /// The ids of every option the agent ever marked as a mode, also one that
    /// the model it is in lacks, or has with a single value.
    pub(crate) fn known_modes(&self) -> impl Iterator<Item = String> + '_ {
        let lists = self.model_lists.values().flatten();
        (self.config_options.iter().chain(lists))
            .filter(|raw| is_mode(raw))
            .filter_map(|raw| raw["id"].as_str().map(str::to_string))
    }

    /// The model a turn runs in: the one its session (this) says it is in, else
    /// the one the turn asks for, else the agent's of the last list.
    pub(crate) fn turn_model(&self, asked: Option<&str>, shared: &AgentCache) -> String {
        let current = |cache: &AgentCache| cache.model().and_then(|m| m.current);
        (current(self).or_else(|| asked.map(str::to_string)))
            .or_else(|| current(shared))
            .unwrap_or_default()
    }

    /// The effort the agent starts with in `model`.
    pub(crate) fn default_effort(&self, model: &str) -> Option<String> {
        self.in_model(model).effort().and_then(|e| e.current)
    }

    /// Whether any of the agent's models has the effort `level`.
    pub(crate) fn knows_effort(&self, level: &str) -> bool {
        let has = |cache: &AgentCache| {
            let levels = cache.effort().map(|effort| effort.values);
            levels.is_some_and(|levels| levels.iter().any(|(value, _)| value == level))
        };
        has(self) || (self.model_lists.keys()).any(|model| has(&self.in_model(model)))
    }

    /// The listed options that hold for any model.
    fn shared_options(&self) -> Vec<Value> {
        let effort = self.effort_index();
        let of_model = |option: &Value| {
            let category = option.get("category").and_then(Value::as_str);
            category.is_some_and(|c| MODEL_CATEGORIES.contains(&c))
        };
        (self.config_options.iter().enumerate())
            .filter(|(i, option)| Some(*i) != effort && !of_model(option))
            .map(|(_, option)| option.clone())
            .collect()
    }
}

/// Puts the probe's session in each model once, to learn its options; the
/// session is deleted after. Only for the adapters of Codex and of Cursor's
/// library, which keep a pick in the session: another agent may save it as the
/// person's default model.
pub(crate) async fn open_models(
    agent: &AgentProcess,
    cache: &mut AgentCache,
    session_id: &str,
    limit: Duration,
) {
    let adapter = package_name(CODEX_ACP);
    let (Some(info), Some(model)) = (&cache.agent_info, cache.model()) else {
        return;
    };
    let is_codex = info.name == adapter;
    if !is_codex && info.name != GROK_BUILD.id || !cache.is_config_option(&model.id) {
        return;
    }
    let Some(first) = model.current.clone() else {
        return;
    };
    let effort = cache.effort();
    let set = |id: &str, value: &str| {
        let params =
            wire::set_config_option(agent.rpc.wire(), session_id, id, Some("select"), value);
        async move { agent.rpc.request("session/set_config_option", params).await }
    };
    let open = async {
        for (value, _) in model.values.iter().filter(|(value, _)| *value != first) {
            // A model it refuses stays unknown.
            let Ok(answer) = set(&model.id, value).await else {
                continue;
            };
            cache.learn_answer(&answer);
            // Cursor's starts each model at its own values.
            if !is_codex {
                continue;
            }
            // Codex takes the effort along to the next model where that has
            // it, as it does in a chat: each is entered with the first one's.
            let mut now = AgentCache::new("");
            now.absorb_config_answer(&answer);
            let Some(effort) = &effort else { continue };
            if now.effort().and_then(|e| e.current) != effort.current {
                let _ = set(&model.id, &first).await;
                if let Some(level) = &effort.current {
                    let _ = set(&effort.id, level).await;
                }
            }
        }
    };
    if timeout(limit, open).await.is_err() {
        tracing::debug!("the agent was too slow to open each of its models");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn select(id: &str, category: &str, current: &str, values: &[&str]) -> Value {
        let options: Vec<Value> = (values.iter())
            .map(|v| json!({"value": v, "name": v}))
            .collect();
        json!({"id": id, "name": id, "category": category, "type": "select", "currentValue": current, "options": options})
    }

    fn list(model: &str, effort: &str, efforts: &[&str]) -> Value {
        json!({"configOptions": [
            select("model", "model", model, &["a", "b", "c"]),
            select("effort", "thought_level", effort, efforts),
            select("mode", "mode", "default", &["default", "auto"]),
        ]})
    }

    fn efforts(cache: &AgentCache, model: &str) -> Vec<String> {
        let effort = cache.in_model(model).effort();
        let values = effort.map(|e| e.values).unwrap_or_default();
        values.into_iter().map(|(value, _)| value).collect()
    }

    fn effort(cache: &AgentCache, model: &str) -> Option<String> {
        cache.in_model(model).effort().and_then(|e| e.current)
    }

    #[test]
    fn each_model_keeps_the_options_it_came_with() {
        let mut cache = AgentCache::new("fp");
        cache.absorb_session(&list("a", "low", &["low", "high"]));
        assert!(cache.absorb_config_answer(&list("b", "max", &["low", "max"])));
        assert_eq!(efforts(&cache, "a"), ["low", "high"]);
        assert_eq!(efforts(&cache, "b"), ["low", "max"]);
        // Nobody opened `c`: its effort levels are not known, its mode is.
        assert!(efforts(&cache, "c").is_empty());
        let ids: Vec<String> = (cache.in_model("c").chat_options().into_iter())
            .map(|o| o.id)
            .collect();
        assert_eq!(ids, ["mode"]);
        // The model's own option is not kept with them.
        assert!(cache.model_lists["a"].iter().all(|o| o["id"] != "model"));
    }

    #[test]
    fn a_chats_values_are_not_what_the_agent_starts_with() {
        let mut cache = AgentCache::new("fp");
        cache.absorb_session(&list("a", "low", &["low", "high"]));
        cache.absorb_config_answer(&list("a", "high", &["low", "high"]));
        assert_eq!(effort(&cache, "a").as_deref(), Some("low"));
        // No longer offered: then nothing is known.
        cache.absorb_config_answer(&list("a", "high", &["high", "max"]));
        assert_eq!(effort(&cache, "a"), None);
        cache.absorb_config_answer(&list("b", "max", &["low", "max"]));
        assert_eq!(effort(&cache, "b"), None);
        // An answer in the probe's session has the agent's own.
        cache.learn_answer(&list("c", "max", &["low", "max"]));
        assert_eq!(effort(&cache, "c").as_deref(), Some("max"));
        assert_eq!(cache.model().and_then(|m| m.current), Some("b".into()));
    }

    #[test]
    fn a_probe_keeps_the_lists_of_the_same_version() {
        let version = |v: &str| json!({"agentInfo": {"name": "x", "version": v}});
        let mut old = AgentCache::new("fp");
        old.absorb_initialize(&version("1"));
        old.absorb_session(&list("a", "low", &["low", "high"]));
        old.absorb_config_answer(&list("b", "max", &["low", "max"]));
        for (v, known) in [("1", 2), ("2", 1)] {
            let mut new = AgentCache::new("fp");
            new.absorb_initialize(&version(v));
            new.absorb_session(&list("a", "high", &["high", "max"]));
            new.keep_model_lists(&old);
            assert_eq!(new.model_lists.len(), known, "version {v}");
            assert_eq!(efforts(&new, "a"), ["high", "max"]);
        }
    }

    // Prevents: every model but the first losing its effort levels because the
    // agent was signed out for a while.
    #[test]
    fn a_probe_that_finds_no_agent_loses_no_list() {
        let version = |v: &str| json!({"agentInfo": {"name": "x", "version": v}});
        let mut known = AgentCache::new("fp");
        known.absorb_initialize(&version("1"));
        known.absorb_session(&list("a", "low", &["low", "high"]));
        known.absorb_config_answer(&list("b", "max", &["low", "max"]));
        // It may not even say its version, or already have another one.
        for told in [None, Some("1"), Some("2")] {
            let mut away = AgentCache::new("fp");
            away.status = ProbeStatus::SignIn;
            if let Some(v) = told {
                away.absorb_initialize(&version(v));
            }
            away.keep_model_lists(&known);
            // And once more, before anybody signs in.
            let mut still = AgentCache::new("fp");
            still.status = ProbeStatus::Failed;
            still.keep_model_lists(&away);
            for (v, lists) in [("1", 2), ("2", 1)] {
                let mut back = AgentCache::new("fp");
                back.absorb_initialize(&version(v));
                back.absorb_session(&list("a", "low", &["low", "high"]));
                back.keep_model_lists(&still);
                assert_eq!(back.model_lists.len(), lists, "{told:?}, then version {v}");
                assert_eq!(back.lists_of, None);
            }
        }
    }

    #[test]
    fn a_list_that_names_no_model_is_not_filed_under_an_older_one() {
        let mut cache = AgentCache::new("fp");
        let effort = |current: &str, values: &[&str]| {
            json!([select("effort", "thought_level", current, values)])
        };
        cache.absorb_session(&json!({
            "configOptions": effort("low", &["low", "high"]),
            "models": {"availableModels": [{"modelId": "a"}, {"modelId": "b"}], "currentModelId": "a"},
        }));
        cache.absorb_config_answer(&json!({"configOptions": effort("max", &["max"])}));
        assert_eq!(efforts(&cache, "a"), ["low", "high"]);
        assert_eq!(cache.model_lists.len(), 1);
    }

    #[test]
    fn a_model_no_longer_offered_is_forgotten() {
        let mut cache = AgentCache::new("fp");
        cache.absorb_session(&list("a", "low", &["low", "high"]));
        cache.absorb_session(&json!({"configOptions": [select("model", "model", "b", &["b"])]}));
        assert_eq!(cache.model_lists.keys().collect::<Vec<_>>(), ["b"]);
    }

    // Prevents: a reset that puts the agent in a looser mode than the options
    // view shows, because a model was learned while it started in that one.
    #[test]
    fn a_reset_mode_is_the_one_shown_whatever_the_model() {
        let session = |model: &str, mode: &str| {
            json!({"configOptions": [
                select("model", "model", model, &["a", "b"]),
                select("mode", "mode", mode, &["default", "auto"]),
            ]})
        };
        let mut cache = AgentCache::new("fp");
        cache.absorb_session(&session("a", "auto"));
        cache.absorb_session(&session("b", "default"));
        let shown = Some(OptionValue::Text("default".into()));
        assert_eq!(cache.reset_value("a", "mode", true), shown);
        assert_eq!(cache.reset_value("", "mode", true), shown);
        // The last list has no mode, so the view shows none.
        cache.absorb_session(
            &json!({"configOptions": [select("model", "model", "b", &["a", "b"])]}),
        );
        assert_eq!(cache.reset_value("a", "mode", true), None);
    }

    #[test]
    fn a_turn_runs_in_the_sessions_model_else_the_one_asked_for() {
        let mut shared = AgentCache::new("fp");
        shared.absorb_session(&list("a", "low", &["low"]));
        let silent = AgentCache::new("fp");
        assert_eq!(silent.turn_model(Some("b"), &shared), "b");
        assert_eq!(silent.turn_model(None, &shared), "a");
        assert_eq!(shared.turn_model(Some("b"), &silent), "a");
    }

    // Prevents: one chat's pick becoming what another chat's reset goes to.
    #[test]
    fn an_option_first_seen_in_a_chat_has_no_known_default() {
        let with = |model: &str, on: Option<bool>| {
            let mut options = vec![select("model", "model", model, &["a", "b"])];
            options.extend(on.map(
                |on| json!({"id": "fast", "name": "Fast", "type": "boolean", "currentValue": on}),
            ));
            json!({ "configOptions": options })
        };
        let mut cache = AgentCache::new("fp");
        cache.absorb_session(&with("a", None));
        cache.keeping_currents(|c| {
            c.absorb_config_answer(&with("b", Some(true)));
        });
        assert_eq!(cache.default_of("b", "fast"), None);
        // A new session says it, for every model that has the option.
        cache.absorb_session(&with("b", Some(false)));
        for model in ["a", "b"] {
            let off = Some(OptionValue::Bool(false));
            assert_eq!(cache.default_of(model, "fast"), off, "{model}");
        }
    }

    #[test]
    fn a_speed_belongs_to_its_model() {
        let fast = json!({"id": "fast-mode", "name": "Fast mode", "category": "speed", "type": "boolean", "currentValue": false});
        let model = |current: &str| select("model", "model", current, &["a", "b"]);
        let mut cache = AgentCache::new("fp");
        cache.absorb_session(&json!({"configOptions": [model("a"), fast]}));
        let speed = cache.in_model("a").chat_options();
        assert_eq!(speed[0].current, Some(OptionValue::Bool(false)));
        assert!(cache.in_model("b").chat_options().is_empty());
    }
}
