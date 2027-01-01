//! What a probe learned about an agent, kept in state under `SCOPE` with the
//! agent key as the state key. It takes in ACP replies and updates as they
//! come, and answers the agent's model, effort and mode options from them.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::options::{AgentOption, Choice, Kind, OptionValue};
use crate::permission::single_line;

pub const SCOPE: &str = "acp_client_agent";
/// Kiro's own method that compacts a session.
pub(crate) const KIRO_COMPACT: &str = "_kiro/session/compact";

const MAX_SIGN_IN_LINE_CHARS: usize = 300;
const MAX_SIGN_IN_DESCRIPTION_CHARS: usize = 200;
const MAX_COMMANDS: usize = 200;
const MAX_COMMAND_NAME_CHARS: usize = 64;
const MAX_COMMAND_TEXT_CHARS: usize = 200;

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
    /// fx offers to take another prompt while it works.
    #[serde(default)]
    pub fx_steering: bool,
    /// The agent answers `auth/status`; a cache stored before this reads false.
    #[serde(default)]
    pub auth_status: bool,
    /// `session/new`, `load` and `resume` take `additionalDirectories`; a
    /// cache stored before this reads false.
    #[serde(default)]
    pub additional_directories: bool,
    /// `session/new`, `load` and `resume` take a `systemPrompt` to append; a
    /// cache stored before this reads false.
    #[serde(default)]
    pub system_prompt: bool,
    /// v1 `auth.logout`; v2 has no such marker. A cache stored before this reads false.
    #[serde(default)]
    pub logout: bool,
    /// The agent deletes a session on `session/delete`; a cache stored
    /// before this reads false.
    #[serde(default)]
    pub delete: bool,
    /// The agent lists `_kiro/session/compact` among its own methods; a
    /// cache stored before this reads false.
    #[serde(default)]
    pub kiro_compact: bool,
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

/// Names that tell an effort from another option where the agent does not say
/// which it is. Never what an agent may offer: that is its own list.
const LEVEL_NAMES: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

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
    /// The window of a model in tokens, by its id as the model option has it
    /// ([`AgentCache::learn_windows`]); a cache stored before this reads none.
    #[serde(default)]
    pub windows: BTreeMap<String, u64>,
    pub auth_methods: Vec<Value>,
    pub probed_at_ms: u64,
    /// Raw ACP `availableCommands`, from the last `available_commands_update`;
    /// a cache stored before this reads none.
    #[serde(default)]
    pub available_commands: Option<Vec<Value>>,
    /// An offer of ACP v2 was answered with v1 or an error, so turns offer
    /// v1; a cache stored before this reads false.
    #[serde(default)]
    pub v2_refused: bool,
    /// The legacy `modes` were dropped as thinking levels; a cache stored
    /// before this reads false.
    #[serde(default)]
    pub modes_were_thinking_levels: bool,
    /// By model id, the raw options the agent listed while it was in that
    /// model, the model's own left out (see `model_lists`); a cache stored
    /// before this has none.
    #[serde(default)]
    pub model_lists: BTreeMap<String, Vec<Value>>,
    /// The agent the lists are of, where a probe that found it signed out or
    /// failed only kept them; else they are of `agent_info`.
    #[serde(default)]
    pub lists_of: Option<AgentInfo>,
    /// In a session's cache, the ids of the options it did not list itself:
    /// they are the agent's last list's (`take_option`).
    #[serde(skip)]
    pub lent: BTreeSet<String>,
    /// The program has answered as an agent, in this probe or an earlier one:
    /// what shows a built-in whose command's name other programs have too. A
    /// cache stored before this reads false.
    #[serde(default)]
    pub answered: bool,
}

/// An agent's slash command as the menu can show and send it: a name that
/// is one token, a description and hint on one line, nothing else. None for
/// a name that is not one token or too long to be a real command.
fn command_row(command: &Value) -> Option<Value> {
    let name = command.get("name")?.as_str()?.trim_start_matches('/');
    if name.is_empty()
        || name.chars().count() > MAX_COMMAND_NAME_CHARS
        || name.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let text = |v: Option<&Value>| {
        single_line(
            v.and_then(Value::as_str).unwrap_or(""),
            MAX_COMMAND_TEXT_CHARS,
        )
    };
    let hint = text(command.get("input").and_then(|i| i.get("hint")));
    let input = if hint.is_empty() {
        Value::Null
    } else {
        serde_json::json!({"hint": hint})
    };
    Some(
        serde_json::json!({"name": name, "description": text(command.get("description")), "input": input}),
    )
}

/// Agents disagree on the case of some keys (`agy` sends both), so both are read.
pub(crate) fn field<'a>(v: &'a Value, camel: &str, snake: &str) -> Option<&'a Value> {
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

/// What to do for a terminal sign-in method: sign in from Settings, where
/// the app runs it, or run its command; only the command where the app
/// cannot run it (on Windows, or a method the sign-in cannot read).
/// The command stays named: a chat can be read outside the ADE. None when it
/// is not one or its command cannot be shown on one line. Neither the
/// method's `env` nor the entry's is shown: they may hold keys.
fn terminal_sign_in(method: &Value, command: &str, args: &[String]) -> Option<String> {
    if method.get("type").and_then(Value::as_str) != Some("terminal") {
        return None;
    }
    let extra: Vec<&str> = match method.get("args") {
        None => Vec::new(),
        Some(Value::Array(extra)) => extra.iter().map(Value::as_str).collect::<Option<_>>()?,
        Some(_) => return None,
    };
    let words: Vec<&str> = std::iter::once(command)
        .chain(args.iter().map(String::as_str))
        .chain(extra)
        .collect();
    if words.iter().any(|w| w.chars().any(char::is_control)) {
        return None;
    }
    let line = words
        .iter()
        .map(|w| shell_word(w))
        .collect::<Vec<_>>()
        .join(" ");
    if line.chars().count() > MAX_SIGN_IN_LINE_CHARS {
        return None;
    }
    let runs = !crate::sign_in::usable(std::slice::from_ref(method), &[]).is_empty();
    let mut text = if runs {
        format!("Sign in from this harness's settings, or run `{line}` in a terminal")
    } else {
        format!("Run `{line}` in a terminal")
    };
    let description = method
        .get("description")
        .and_then(Value::as_str)
        .map(|d| single_line(d, MAX_SIGN_IN_DESCRIPTION_CHARS))
        .filter(|d| !d.is_empty());
    if let Some(description) = description {
        text.push_str(&format!(" ({description})"));
    }
    Some(text)
}

/// `word` as a POSIX shell reads it back: bare when safe, else single-quoted.
fn shell_word(word: &str) -> String {
    let bare = |c: char| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c);
    if !word.is_empty() && word.chars().all(bare) {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// The option kinds whose pick makes a chat ask, by category or id.
/// `autopilot` is Kiro's, and here for every agent: behind a wrapper nobody
/// can tell that it is Kiro.
pub(crate) const PERMISSION_OPTIONS: [&str; 3] = ["mode", "collaboration_mode", "autopilot"];

/// The choice `value` of `item`, with its name and description.
fn choice(item: &Value, value: &str) -> Choice {
    let words = |key| item.get(key).and_then(Value::as_str).map(str::to_string);
    Choice {
        value: value.to_string(),
        name: words("name").unwrap_or_else(|| value.to_string()),
        description: words("description"),
    }
}

/// Option values, with grouped options (`{group, name, options}`) flattened.
fn choices(options: &[Value], out: &mut Vec<Choice>) {
    for option in options {
        if let Some(group) = option.get("options").and_then(Value::as_array) {
            choices(group, out);
        } else if let Some(value) = option.get("value").and_then(Value::as_str) {
            out.push(choice(option, value));
        }
    }
}

/// The values of the raw option's `options`.
pub(crate) fn option_choices(option: &Value) -> Vec<Choice> {
    let mut out = Vec::new();
    let options = option.get("options").and_then(Value::as_array);
    choices(options.map_or(&[], Vec::as_slice), &mut out);
    out
}

fn pairs(choices: Vec<Choice>) -> Vec<(String, String)> {
    choices.into_iter().map(|c| (c.value, c.name)).collect()
}

/// The items of a legacy `models` or `modes` field; each key pair is (camel, snake).
fn legacy_choices(raw: &Value, available: (&str, &str), item_id: (&str, &str)) -> Vec<Choice> {
    field(raw, available.0, available.1)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| Some(choice(item, &text(item, item_id.0, item_id.1)?)))
        .collect()
}

/// A legacy `models` or `modes` field read as a select; each key pair is (camel, snake).
fn legacy(
    raw: &Value,
    id: &str,
    available: (&str, &str),
    current: (&str, &str),
    item_id: (&str, &str),
) -> SelectOption {
    SelectOption {
        id: id.to_string(),
        current: text(raw, current.0, current.1),
        values: pairs(legacy_choices(raw, available, item_id)),
    }
}

/// The option of `category` in `options`, else the one whose id is `category`.
/// Of several in the category the one with that id: fx lists the service its
/// models come from as a `model` option too, and first.
pub(crate) fn option_at(options: &[Value], category: &str) -> Option<usize> {
    let is = |o: &Value, key: &str| o.get(key).and_then(Value::as_str) == Some(category);
    let both = |o: &Value| is(o, "category") && is(o, "id");
    let by = |key: &str| options.iter().position(|o| is(o, key));
    (options.iter().position(both))
        .or_else(|| by("category"))
        .or_else(|| by("id"))
}

/// Whether the raw option decides what the agent asks: by its category or id.
pub(crate) fn is_mode(raw: &Value) -> bool {
    let tags = ["category", "id"].map(|key| raw.get(key).and_then(Value::as_str));
    (tags.into_iter().flatten()).any(|tag| PERMISSION_OPTIONS.contains(&tag))
}

/// A config option a chat can pick: a select of two values or more, or a switch.
fn chat_option(raw: &Value) -> Option<AgentOption> {
    let id = raw.get("id")?.as_str()?;
    let kind = match raw.get("type")?.as_str()? {
        "boolean" => Kind::Boolean,
        "select" => match option_choices(raw) {
            values if values.len() >= 2 => Kind::Select(values),
            _ => return None,
        },
        _ => return None,
    };
    let words = |key| raw.get(key).and_then(Value::as_str).map(str::to_string);
    Some(AgentOption {
        id: id.to_string(),
        name: words("name").unwrap_or_else(|| id.to_string()),
        description: words("description"),
        kind,
        permission: is_mode(raw),
        current: field(raw, "currentValue", "current_value")
            .and_then(|v| serde_json::from_value(v.clone()).ok()),
    })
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
            windows: BTreeMap::new(),
            auth_methods: Vec::new(),
            probed_at_ms: 0,
            available_commands: None,
            v2_refused: false,
            modes_were_thinking_levels: false,
            model_lists: BTreeMap::new(),
            lists_of: None,
            lent: BTreeSet::new(),
            answered: false,
        }
    }

    pub fn absorb_initialize(&mut self, result: &Value) {
        self.protocol_version =
            field(result, "protocolVersion", "protocol_version").and_then(Value::as_u64);
        // A v1 answer may carry stray v2 keys: only a 2 without v1 caps is v2.
        let v2 = self.protocol_version == Some(2)
            && field(result, "agentCapabilities", "agent_capabilities").is_none();
        // v2 renames `agentInfo` to `info`.
        let info = field(result, "agentInfo", "agent_info")
            .or_else(|| result.get("info").filter(|v| v2 && !v.is_null()));
        self.agent_info = info.and_then(|info| {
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
        self.auth_methods = field(result, "authMethods", "auth_methods")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if v2 {
            return self.absorb_v2_caps(&result["capabilities"]);
        }
        let none = Value::Null;
        let agent = field(result, "agentCapabilities", "agent_capabilities").unwrap_or(&none);
        let session = field(agent, "sessionCapabilities", "session_capabilities").unwrap_or(&none);
        let prompt = field(agent, "promptCapabilities", "prompt_capabilities").unwrap_or(&none);
        let methods = agent.pointer("/_meta/kiro/extensionMethods");
        let methods = methods.and_then(Value::as_array);
        self.caps = AgentCaps {
            load_session: field(agent, "loadSession", "load_session") == Some(&Value::Bool(true)),
            resume: advertised(session.get("resume")),
            close: advertised(session.get("close")),
            list: advertised(session.get("list")),
            additional_directories: advertised(
                session
                    .get("additionalDirectories")
                    .or_else(|| session.get("additional_directories"))
                    .filter(|v| !v.is_null()),
            ),
            system_prompt: advertised(
                field(session, "systemPrompt", "system_prompt").filter(|v| !v.is_null()),
            ),
            fx_steering: agent.pointer("/_meta/fx/steering") == Some(&Value::Bool(true)),
            prompt_image: prompt.get("image") == Some(&Value::Bool(true)),
            delete: advertised(session.get("delete").filter(|v| !v.is_null())),
            kiro_compact: methods.is_some_and(|all| all.iter().any(|m| m == KIRO_COMPACT)),
            // `advertised` counts `null` as present, so it is dropped first.
            auth_status: advertised(
                agent
                    .get("auth")
                    .and_then(|a| a.get("status"))
                    .filter(|v| !v.is_null()),
            ),
            logout: advertised(
                agent
                    .get("auth")
                    .and_then(|a| a.get("logout"))
                    .filter(|v| !v.is_null()),
            ),
        };
    }

    /// v2 markers are objects, `null` is none; a `session` marker brings
    /// resume, list and close as baseline, and resume replays history.
    fn absorb_v2_caps(&mut self, caps: &Value) {
        let marked = |path: &str| advertised(caps.pointer(path).filter(|v| !v.is_null()));
        let session = marked("/session");
        self.caps = AgentCaps {
            load_session: session,
            resume: session,
            close: session,
            list: session,
            fx_steering: false,
            prompt_image: marked("/session/prompt/image"),
            auth_status: marked("/auth/status"),
            additional_directories: marked("/session/additionalDirectories"),
            system_prompt: marked("/session/systemPrompt"),
            logout: false,
            delete: marked("/session/delete"),
            kiro_compact: false,
        };
    }

    /// A `session/new`, `session/load` or `session/resume` result. A field it
    /// leaves out keeps what is known.
    pub fn absorb_session(&mut self, result: &Value) {
        self.absorb_config_options(result);
        if let Some(models) = result.get("models").filter(|v| !v.is_null()) {
            self.legacy_models = Some(models.clone());
        }
        if let Some(modes) = result.get("modes").filter(|v| !v.is_null()) {
            self.modes_were_thinking_levels = self.thinking_levels(modes);
            self.legacy_modes = (!self.modes_were_thinking_levels).then(|| modes.clone());
        }
        // Without a list, the one known is of an earlier session.
        if field(result, "configOptions", "config_options").is_some() {
            self.learn_model(true);
        }
    }

    /// Drops legacy `modes` that are thinking levels: a cache an earlier
    /// version stored kept them. A model change may have left other effort
    /// values beside them since, so here the level names decide too.
    pub fn drop_thinking_level_modes(&mut self) {
        let Some(modes) = self.legacy_modes.as_ref() else {
            return;
        };
        let ids = legacy_choices(modes, ("availableModes", "available_modes"), ("id", "id"));
        let level = |id: &str| LEVEL_NAMES.contains(&id);
        let named =
            self.effort().is_some() && !ids.is_empty() && ids.iter().all(|c| level(&c.value));
        if named || self.thinking_levels(modes) {
            self.modes_were_thinking_levels = true;
            self.legacy_modes = None;
        }
    }

    /// One `session/update`'s `update`; kinds that say nothing about the
    /// agent's options, window or slash commands are ignored.
    pub fn absorb_update(&mut self, update: &Value) {
        match field(update, "sessionUpdate", "session_update").and_then(Value::as_str) {
            Some("config_option_update") => {
                self.absorb_config_options(update);
                self.learn_model(false);
            }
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
            Some("available_commands_update") => {
                if let Some(commands) = field(update, "availableCommands", "available_commands")
                    .and_then(Value::as_array)
                {
                    self.available_commands = Some(
                        commands
                            .iter()
                            .filter_map(command_row)
                            .take(MAX_COMMANDS)
                            .collect(),
                    );
                }
            }
            _ => {}
        }
    }

    /// The answer to an option change. Only a non-empty list replaces the
    /// options: the schema calls it the full set, and an empty or missing
    /// one says nothing. Returns whether it did.
    pub fn absorb_config_answer(&mut self, answer: &Value) -> bool {
        match field(answer, "configOptions", "config_options").and_then(Value::as_array) {
            Some(options) if !options.is_empty() => {
                self.config_options = options.clone();
                self.lent.clear();
                self.learn_model(false);
                true
            }
            _ => false,
        }
    }

    /// As [`Self::absorb_config_answer`]. With `keep_model`, an answer that
    /// leaves the models out doesn't take away the ones known.
    pub fn absorb_set_answer(&mut self, answer: &Value, keep_model: bool) -> bool {
        let index = self.option_index("model").filter(|_| keep_model);
        let known = index.map(|index| self.config_options[index].clone());
        let listed = self.absorb_config_answer(answer);
        if listed && self.option_index("model").is_none() {
            self.config_options.extend(known);
        }
        listed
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
        self.select_at(self.effort_index()?, "thought_level")
    }

    /// The effort option with its texts, as `chat_options` has the others;
    /// None without a value to pick.
    pub fn effort_option(&self) -> Option<AgentOption> {
        let raw = &self.config_options[self.effort_index()?];
        let values = option_choices(raw);
        let words = |key| raw.get(key).and_then(Value::as_str).map(str::to_string);
        (!values.is_empty()).then(|| AgentOption {
            id: words("id").unwrap_or_else(|| "thought_level".to_string()),
            name: words("name").unwrap_or_else(|| "Effort".to_string()),
            description: words("description"),
            kind: Kind::Select(values),
            permission: false,
            current: text(raw, "currentValue", "current_value").map(OptionValue::Text),
        })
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
        let (index, legacy) = match kind {
            OptionKind::Model => (
                self.option_index("model"),
                Some((
                    &mut self.legacy_models,
                    "currentModelId",
                    "current_model_id",
                )),
            ),
            OptionKind::Effort => (self.effort_index(), None),
            OptionKind::Mode => (
                self.option_index("mode"),
                Some((&mut self.legacy_modes, "currentModeId", "current_mode_id")),
            ),
        };
        if let Some((Some(Value::Object(raw)), camel, snake)) = legacy {
            raw.remove(snake);
            raw.insert(camel.into(), Value::String(value.into()));
        }
        if let Some(option) = index.and_then(|i| self.config_options[i].as_object_mut()) {
            option.remove("current_value");
            option.insert("currentValue".into(), Value::String(value.into()));
        }
    }

    /// Every option but the model and the effort, the permission ones
    /// first, `mode` before the others. An agent on v1 that lists only the
    /// legacy `modes` has them as the option `mode`: v2 cannot set them.
    pub fn chat_options(&self) -> Vec<AgentOption> {
        let skip = [self.option_index("model"), self.effort_index()];
        let mode = self.option_index("mode");
        let mut options: Vec<(bool, AgentOption)> = (self.config_options.iter().enumerate())
            .filter(|(i, _)| !skip.contains(&Some(*i)))
            .filter_map(|(i, raw)| Some((Some(i) != mode, chat_option(raw)?)))
            .collect();
        let legacy = self.legacy_modes.as_ref().filter(|_| mode.is_none());
        if let Some(raw) = legacy.filter(|_| self.protocol_version != Some(2)) {
            let values = legacy_choices(raw, ("availableModes", "available_modes"), ("id", "id"));
            if values.len() >= 2 {
                let current = text(raw, "currentModeId", "current_mode_id");
                options.push((
                    false,
                    AgentOption {
                        id: "mode".into(),
                        name: "Mode".into(),
                        description: None,
                        kind: Kind::Select(values),
                        permission: true,
                        current: current.map(OptionValue::Text),
                    },
                ));
            }
        }
        // An id names one option: the first of several with it wins.
        let mut seen = std::collections::HashSet::new();
        options.retain(|(_, o)| seen.insert(o.id.clone()));
        options.sort_by_key(|(not_mode, o)| (*not_mode, !o.permission));
        options.into_iter().map(|(_, o)| o).collect()
    }

    /// Records `value` as the current one of the chat option `id`.
    pub fn set_option(&mut self, id: &str, value: &OptionValue) {
        let raw = self.config_options.iter_mut().find(|o| o["id"] == id);
        if let Some(option) = raw.and_then(Value::as_object_mut) {
            option.remove("current_value");
            option.insert("currentValue".into(), json!(value));
        } else if let (Some(Value::Object(modes)), "mode", OptionValue::Text(value)) =
            (&mut self.legacy_modes, id, value)
        {
            modes.remove("current_mode_id");
            modes.insert("currentModeId".into(), Value::String(value.clone()));
        }
    }

    /// The id of the chat option the entry's `mode` sets: the config option
    /// `mode()` reads, else the legacy modes.
    pub fn mode_id(&self) -> Option<String> {
        match self.option_index("mode") {
            Some(i) => self.config_options[i]["id"].as_str().map(str::to_string),
            None => self.legacy_modes.as_ref().map(|_| "mode".to_string()),
        }
    }

    /// True when each id of the legacy `modes` is a value of the effort
    /// option: they are thinking levels (pi-acp's), no mode. Asked only of
    /// the answer that brings both, as a later model change narrows the
    /// effort option alone.
    fn thinking_levels(&self, modes: &Value) -> bool {
        let efforts = self.effort().map(|e| e.values).unwrap_or_default();
        let ids = legacy_choices(modes, ("availableModes", "available_modes"), ("id", "id"));
        !efforts.is_empty()
            && (ids.iter()).all(|c| efforts.iter().any(|(value, _)| *value == c.value))
    }

    /// Runs `f`, then puts back each chat option's current value that is still offered.
    pub fn keeping_currents(&mut self, f: impl FnOnce(&mut AgentCache)) {
        let before = self.chat_options();
        f(self);
        for option in self.chat_options() {
            let old = before.iter().find(|o| o.id == option.id);
            if let Some(old) = old.and_then(|o| o.current.as_ref())
                && option.offers(old)
            {
                self.set_option(&option.id, old);
            }
        }
    }

    /// Whether a session said which config options it has. One resumed without
    /// them has those of the agent's last list.
    pub(crate) fn lists_options(&self) -> bool {
        let own = |o: &Value| o["id"].as_str().is_none_or(|id| !self.lent.contains(id));
        self.config_options.iter().any(own)
    }

    /// The mode as `from` lists it now, in place of the one here.
    pub(crate) fn renew_mode(&mut self, from: &AgentCache) {
        let Some(at) = from.option_index("mode") else {
            self.legacy_modes = from.legacy_modes.clone();
            return;
        };
        let raw = from.config_options[at].clone();
        match self.option_index("mode") {
            Some(here) => self.config_options[here] = raw,
            None => self.config_options.push(raw),
        }
    }

    /// Copies the chat option `id` from `from`, with no current value.
    pub fn take_option(&mut self, from: &AgentCache, id: &str) {
        if let Some(raw) = from.config_options.iter().find(|o| o["id"] == id) {
            self.config_options.push(raw.clone());
            self.lent.insert(id.to_string());
        } else if id == "mode" {
            self.legacy_modes = from.legacy_modes.clone();
        }
        self.forget_option(id);
    }

    /// Drops the option `id` that `take_option` took.
    pub fn give_back(&mut self, id: &str) {
        if self.lent.remove(id) {
            self.config_options.retain(|o| o["id"] != id);
        }
    }

    /// Drops the current value of the chat option `id`.
    pub fn forget_option(&mut self, id: &str) {
        let option = self.config_options.iter_mut().find(|o| o["id"] == id);
        let (raw, keys) = match option {
            Some(raw) => (Some(raw), ["currentValue", "current_value"]),
            None => (
                self.legacy_modes.as_mut().filter(|_| id == "mode"),
                ["currentModeId", "current_mode_id"],
            ),
        };
        if let Some(raw) = raw.and_then(Value::as_object_mut) {
            raw.retain(|key, _| !keys.contains(&key.as_str()));
        }
    }

    /// `reported`, by the config options alone.
    pub fn listed(&self, id: &str) -> Option<(String, Option<OptionValue>)> {
        let raw = self.config_options.iter().find(|o| o["id"] == id)?;
        let name = raw["name"].as_str().unwrap_or(id).to_string();
        let now = field(raw, "currentValue", "current_value");
        Some((
            name,
            now.and_then(|v| serde_json::from_value(v.clone()).ok()),
        ))
    }

    /// The name of the option `id` and the value the agent reports for it,
    /// also when it is no chat option (fewer than two values).
    pub fn reported(&self, id: &str) -> Option<(String, Option<OptionValue>)> {
        if let Some(listed) = self.listed(id) {
            return Some(listed);
        }
        let modes = self.legacy_modes.as_ref().filter(|_| id == "mode")?;
        let now = text(modes, "currentModeId", "current_mode_id");
        Some(("Mode".into(), now.map(OptionValue::Text)))
    }

    /// True when `id` names one of the agent's config options, which are set
    /// with `session/set_config_option`.
    pub fn is_config_option(&self, id: &str) -> bool {
        self.config_options
            .iter()
            .any(|o| o.get("id").and_then(Value::as_str) == Some(id))
    }

    /// What to tell a person who must sign in. `command` and `args` are the
    /// entry's: a terminal sign-in method runs its `args` after them.
    pub fn sign_in_detail(&self, command: &str, args: &[String]) -> String {
        if let Some(text) = self
            .auth_methods
            .iter()
            .find_map(|m| terminal_sign_in(m, command, args))
        {
            return text;
        }
        if let Some(method) = crate::sign_in::usable(&self.auth_methods, &[]).first() {
            let hint = [&method.description, &method.name, &method.id]
                .map(|text| single_line(text, MAX_SIGN_IN_DESCRIPTION_CHARS))
                .into_iter()
                .find(|text| !text.is_empty())
                .unwrap_or_default();
            return format!("Sign in from this harness's settings ({hint})");
        }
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
            self.lent.clear();
        }
    }

    /// The option of `category`, else the one whose id is `category`.
    fn option_index(&self, category: &str) -> Option<usize> {
        option_at(&self.config_options, category)
    }

    /// The `thought_level` option, else a select of category `thinking`
    /// with an effort level other than `off` (a `thinking` switch, on/off
    /// or auto, is no effort). `effort` and `set_current` both ask here, so
    /// a change moves the option that was read.
    pub(crate) fn effort_index(&self) -> Option<usize> {
        self.option_index("thought_level").or_else(|| {
            self.config_options.iter().position(|o| {
                o.get("category").and_then(Value::as_str) == Some("thinking")
                    && o.get("type").and_then(Value::as_str) == Some("select")
                    && option_choices(o)
                        .iter()
                        .any(|c| c.value != "off" && LEVEL_NAMES.contains(&c.value.as_str()))
            })
        })
    }

    fn config_option(&self, category: &str) -> Option<SelectOption> {
        self.select_at(self.option_index(category)?, category)
    }

    /// The option at `index`; `fallback` is its id when it has none.
    fn select_at(&self, index: usize, fallback: &str) -> Option<SelectOption> {
        let option = &self.config_options[index];
        Some(SelectOption {
            id: option
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or(fallback)
                .to_string(),
            current: text(option, "currentValue", "current_value"),
            values: pairs(option_choices(option)),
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
                fx_steering: false,
                prompt_image: true,
                auth_status: false,
                additional_directories: false,
                system_prompt: false,
                logout: false,
                delete: false,
                kiro_compact: false,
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
                "session_capabilities": {"close": {}, "delete": {}},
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
                fx_steering: false,
                prompt_image: false,
                auth_status: false,
                additional_directories: false,
                system_prompt: false,
                logout: false,
                delete: true,
                kiro_compact: false,
            }
        );

        let auth = |agent_caps: Value| {
            let mut cache = AgentCache::new("fp");
            cache.absorb_initialize(&json!({"agentCapabilities": agent_caps}));
            cache.caps.auth_status
        };
        assert!(auth(json!({"auth": {"status": {}}})));
        assert!(!auth(json!({})));
        assert!(!auth(json!({"auth": {"status": null}})));
        assert!(!auth(json!({"auth": {"status": false}})));

        let delete = |session_caps: Value| {
            let mut cache = AgentCache::new("fp");
            cache.absorb_initialize(
                &json!({"agentCapabilities": {"sessionCapabilities": session_caps}}),
            );
            cache.caps.delete
        };
        assert!(!delete(json!({"delete": null})));
        assert!(!delete(json!({"delete": false})));
        assert!(!delete(json!({})));

        let compact = |methods: Value| {
            let mut cache = AgentCache::new("fp");
            let meta = json!({"kiro": {"extensionMethods": methods}});
            cache.absorb_initialize(&json!({"agentCapabilities": {"_meta": meta}}));
            cache.caps.kiro_compact
        };
        assert!(compact(json!(["_kiro/knowledge", "_kiro/session/compact"])));
        for other in [json!(["_kiro/knowledge"]), json!([]), json!(null)] {
            assert!(!compact(other));
        }
    }

    #[test]
    fn initialize_reads_the_v2_answer_shape() {
        let mut cache = AgentCache::new("fp");
        cache.absorb_initialize(&json!({
            "protocolVersion": 2,
            "info": {"name": "@agentclientprotocol/codex-acp", "title": "Codex", "version": "2.13.0"},
            "capabilities": {
                "session": {"prompt": {"image": {}, "embeddedContext": {}}, "mcp": {"stdio": {}},
                    "delete": {}, "additionalDirectories": {}},
                "auth": {"status": {}},
            },
            "authMethods": [{"methodId": "chat-gpt", "name": "ChatGPT", "type": "agent"}],
        }));
        assert_eq!(cache.protocol_version, Some(2));
        assert_eq!(
            cache.agent_info,
            Some(AgentInfo {
                name: "@agentclientprotocol/codex-acp".into(),
                title: Some("Codex".into()),
                version: Some("2.13.0".into()),
            })
        );
        assert_eq!(
            cache.caps,
            AgentCaps {
                load_session: true,
                resume: true,
                close: true,
                list: true,
                fx_steering: false,
                prompt_image: true,
                auth_status: true,
                additional_directories: true,
                system_prompt: false,
                logout: false,
                delete: true,
                kiro_compact: false,
            }
        );
        assert_eq!(cache.auth_methods[0]["methodId"], "chat-gpt");

        // No `session` marker: no session baseline, and `null` is no marker.
        let mut bare = AgentCache::new("fp");
        bare.absorb_initialize(&json!({
            "protocolVersion": 2,
            "info": {"name": "a", "version": "1"},
            "capabilities": {"session": null, "auth": {"status": null}},
        }));
        assert_eq!(bare.caps, AgentCaps::default());
    }

    #[test]
    fn a_v1_answer_with_stray_v2_keys_is_read_as_v1() {
        let mut cache = AgentCache::new("fp");
        cache.absorb_initialize(&json!({
            "protocolVersion": 1,
            "agentInfo": {"name": "kiro", "version": "1"},
            "info": {"name": "stray"},
            "agentCapabilities": {"loadSession": true, "promptCapabilities": {"image": true}},
            "capabilities": {},
        }));
        assert_eq!(cache.agent_info.unwrap().name, "kiro");
        assert!(cache.caps.load_session && cache.caps.prompt_image);
        // A 2 that still carries v1 caps is read as v1 too.
        let mut echoed = AgentCache::new("fp");
        echoed.absorb_initialize(&json!({
            "protocolVersion": 2,
            "info": {"name": "stray"},
            "agentCapabilities": {"loadSession": true},
            "capabilities": {},
        }));
        assert!(echoed.caps.load_session);
        assert_eq!(echoed.agent_info, None);
    }

    #[test]
    fn a_cache_stored_without_v2_refused_reads_false() {
        let mut cache = AgentCache::new("fp");
        cache.v2_refused = true;
        let mut stored = serde_json::to_value(&cache).unwrap();
        assert_eq!(stored["v2_refused"], true);
        stored.as_object_mut().unwrap().remove("v2_refused");
        let back: AgentCache = serde_json::from_value(stored).unwrap();
        assert!(!back.v2_refused);
    }

    #[test]
    fn a_cache_stored_without_auth_status_still_reads() {
        let mut stored = serde_json::to_value(AgentCache::new("fp")).unwrap();
        stored["caps"]
            .as_object_mut()
            .unwrap()
            .remove("auth_status");
        stored["caps"].as_object_mut().unwrap().remove("delete");
        let back: AgentCache = serde_json::from_value(stored).unwrap();
        assert!(!back.caps.auth_status);
        assert!(!back.caps.delete);
    }

    #[test]
    fn logout_is_read_from_v1_auth_only() {
        let logout = |answer: Value| {
            let mut cache = AgentCache::new("fp");
            cache.absorb_initialize(&answer);
            cache.caps.logout
        };
        let v1 = |auth: Value| json!({"protocolVersion": 1, "agentCapabilities": {"auth": auth}});
        assert!(logout(v1(json!({"logout": {}}))));
        assert!(!logout(v1(json!({"logout": null}))));
        assert!(!logout(v1(json!({"logout": false}))));
        assert!(!logout(v1(json!({}))));
        assert!(!logout(
            json!({"protocolVersion": 2, "capabilities": {"auth": {"logout": {}}}})
        ));

        let mut stored = serde_json::to_value(AgentCache::new("fp")).unwrap();
        stored["caps"].as_object_mut().unwrap().remove("logout");
        let back: AgentCache = serde_json::from_value(stored).unwrap();
        assert!(!back.caps.logout);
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
        cache.absorb_update(&json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "hi"}}));
        assert_eq!(cache, before);
    }

    #[test]
    fn an_available_commands_update_replaces_the_commands() {
        let mut cache = AgentCache::new("fp");
        assert_eq!(cache.available_commands, None);
        let commands = vec![json!({"name": "review", "description": "Review", "input": null})];
        cache.absorb_update(
            &json!({"sessionUpdate": "available_commands_update", "availableCommands": commands}),
        );
        assert_eq!(cache.available_commands, Some(commands));

        cache.absorb_update(
            &json!({"sessionUpdate": "available_commands_update", "available_commands": []}),
        );
        assert_eq!(cache.available_commands, Some(vec![]));

        // Only a one-token name, a one-line description and hint are kept.
        let long = "x".repeat(65);
        cache.absorb_update(&json!({"sessionUpdate": "available_commands_update", "availableCommands": [
            {"name": "/init", "description": "Write\nAGENTS.md", "input": {"hint": " what to cover "}, "_meta": {"big": true}},
            {"name": "foo bar", "description": "two tokens"},
            {"name": long, "description": "too long"},
            {"name": "", "description": "no name"},
            {"name": "bare", "input": {"hint": ""}},
        ]}));
        assert_eq!(
            cache.available_commands,
            Some(vec![
                json!({"name": "init", "description": "Write AGENTS.md", "input": {"hint": "what to cover"}}),
                json!({"name": "bare", "description": "", "input": null}),
            ])
        );
        let many: Vec<Value> = (0..300).map(|i| json!({"name": format!("c{i}")})).collect();
        cache.absorb_update(
            &json!({"sessionUpdate": "available_commands_update", "availableCommands": many}),
        );
        assert_eq!(cache.available_commands.as_ref().map(Vec::len), Some(200));

        cache.absorb_update(
            &json!({"sessionUpdate": "available_commands_update", "available_commands": []}),
        );
        // An update without a list says nothing.
        cache.absorb_update(&json!({"sessionUpdate": "available_commands_update"}));
        assert_eq!(cache.available_commands, Some(vec![]));

        let mut stored = serde_json::to_value(AgentCache::new("fp")).unwrap();
        stored.as_object_mut().unwrap().remove("available_commands");
        let back: AgentCache = serde_json::from_value(stored).unwrap();
        assert_eq!(back.available_commands, None);
    }

    #[test]
    fn a_config_answer_replaces_the_options_only_when_it_lists_some() {
        let mut cache = AgentCache::new("fp");
        let models = json!({"availableModels": [{"modelId": "m1"}], "currentModelId": "m1"});
        let modes = json!({"availableModes": [{"id": "default"}], "currentModeId": "default"});
        cache.absorb_session(&json!({
            "configOptions": [select("model", "model", "a", json!([{"value": "a"}]))],
            "models": models,
            "modes": modes,
        }));
        let before = cache.clone();
        for answer in [
            json!({}),
            json!({"configOptions": null}),
            json!({"configOptions": []}),
            json!({"configOptions": "x"}),
        ] {
            assert!(!cache.absorb_config_answer(&answer), "{answer}");
            assert_eq!(cache, before, "{answer}");
        }

        let camel = vec![select("model", "model", "b", json!([{"value": "b"}]))];
        assert!(cache.absorb_config_answer(&json!({"configOptions": camel})));
        assert_eq!(cache.config_options, camel);

        let snake = vec![select("mode", "mode", "auto", json!([{"value": "auto"}]))];
        assert!(cache.absorb_config_answer(&json!({"config_options": snake})));
        assert_eq!(cache.config_options, snake);

        assert_eq!(cache.legacy_models, Some(models));
        assert_eq!(cache.legacy_modes, Some(modes));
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

    fn ids(cache: &AgentCache) -> Vec<String> {
        cache.chat_options().into_iter().map(|o| o.id).collect()
    }

    fn two(a: &str, b: &str) -> Value {
        json!([{"value": a, "name": a}, {"value": b, "name": b}])
    }

    #[test]
    fn chat_options_leave_out_model_and_effort() {
        let mut cache = AgentCache::new("fp");
        cache.absorb_session(&json!({"configOptions": [
            select("model", "model", "a", two("a", "b")),
            select("effort", "thought_level", "low", two("low", "high")),
            {"id": "style", "name": "Style", "type": "select", "currentValue": "x", "options": two("x", "y")},
            {"id": "fast", "name": "Fast", "type": "boolean", "currentValue": false},
            select("mode", "mode", "default", two("default", "auto")),
        ]}));
        assert_eq!(ids(&cache), ["mode", "style", "fast"]);
        let options = cache.chat_options();
        assert_eq!(
            options[0].current,
            Some(OptionValue::Text("default".into()))
        );
        assert!(options[0].permission && !options[1].permission);
        assert_eq!(options[2].current, Some(OptionValue::Bool(false)));
    }

    #[test]
    fn chat_options_keep_the_first_of_one_id() {
        let mut cache = AgentCache::new("fp");
        cache.absorb_session(&json!({"configOptions": [
            {"id": "style", "name": "Style", "type": "select", "currentValue": "x", "options": two("x", "y")},
            {"id": "style", "name": "Again", "type": "boolean", "currentValue": true},
        ]}));
        let options = cache.chat_options();
        assert_eq!(options.len(), 1);
        assert_eq!(options[0].name, "Style");
    }

    #[test]
    fn codex_lists_two_permission_options() {
        let mut cache = AgentCache::new("fp");
        cache.absorb_session(&json!({"configOptions": [
            select("model", "model", "gpt-5", two("gpt-5", "gpt-5-mini")),
            {"id": "fast-mode", "name": "Fast mode", "type": "boolean", "currentValue": false},
            {"id": "collaboration_mode", "name": "Collaboration", "type": "select", "currentValue": "default", "options": two("default", "plan")},
            select("mode", "mode", "agent", two("read-only", "agent")),
        ]}));
        let options = cache.chat_options();
        assert_eq!(ids(&cache), ["mode", "collaboration_mode", "fast-mode"]);
        assert!(options[0].permission && options[1].permission);
        assert!(!options[2].permission);
        assert_eq!(options[2].kind, Kind::Boolean);
    }

    #[test]
    fn a_select_with_one_value_is_left_out() {
        let mut cache = AgentCache::new("fp");
        cache.absorb_session(&json!({"configOptions": [
            {"id": "lonely", "name": "Lonely", "type": "select", "currentValue": "x", "options": [{"value": "x"}]},
            {"id": "text", "name": "Text", "type": "text", "currentValue": "x"},
            {"id": "style", "name": "Style", "description": "How it writes", "type": "select", "currentValue": "b", "options": [
                {"group": "g1", "name": "G1", "options": [{"value": "a", "name": "A", "description": "First"}]},
                {"group": "g2", "name": "G2", "options": [{"value": "b"}]},
            ]},
        ]}));
        let options = cache.chat_options();
        assert_eq!(ids(&cache), ["style"]);
        assert_eq!(options[0].name, "Style");
        assert_eq!(options[0].description.as_deref(), Some("How it writes"));
        let choice = |value: &str, name: &str, description: Option<&str>| Choice {
            value: value.into(),
            name: name.into(),
            description: description.map(str::to_string),
        };
        assert_eq!(
            options[0].kind,
            Kind::Select(vec![
                choice("a", "A", Some("First")),
                choice("b", "b", None)
            ])
        );
    }

    #[test]
    fn legacy_modes_are_the_mode_option_on_v1_only() {
        let modes = json!({"availableModes": [
            {"id": "default", "name": "Default", "description": "Asks first"},
            {"id": "plan", "name": "Plan"},
        ], "currentModeId": "default"});
        let mut cache = AgentCache::new("fp");
        cache.protocol_version = Some(1);
        cache.absorb_session(&json!({"modes": modes}));
        let options = cache.chat_options();
        assert_eq!(ids(&cache), ["mode"]);
        assert!(options[0].permission);
        assert_eq!(
            options[0].current,
            Some(OptionValue::Text("default".into()))
        );
        let Kind::Select(values) = &options[0].kind else {
            panic!("a select")
        };
        assert_eq!(values[0].description.as_deref(), Some("Asks first"));

        cache.protocol_version = Some(2);
        assert!(cache.chat_options().is_empty());
    }

    /// A pi-acp `session/new` answer: its legacy `modes` and its
    /// `thought_level` option are both pi's thinking levels.
    fn pi_session() -> Value {
        let levels = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
        let modes: Vec<Value> = levels
            .iter()
            .map(|id| json!({"id": id, "name": format!("Thinking: {id}"), "description": null}))
            .collect();
        let values: Vec<Value> = levels
            .iter()
            .map(|id| json!({"value": id, "name": format!("Thinking: {id}"), "description": null}))
            .collect();
        json!({
            "sessionId": "s",
            "configOptions": [
                {"type": "select", "id": "model", "category": "model", "name": "Model",
                    "currentValue": "anthropic/a", "options": two("anthropic/a", "openai/b")},
                {"type": "select", "id": "thought_level", "category": "thought_level", "name": "Thinking",
                    "currentValue": "medium", "options": values},
            ],
            "models": {"currentModelId": "anthropic/a", "availableModels": [
                {"modelId": "anthropic/a", "name": "a", "description": null},
                {"modelId": "openai/b", "name": "b", "description": null},
            ]},
            "modes": {"currentModeId": "medium", "availableModes": modes},
        })
    }

    #[test]
    fn thinking_levels_sent_as_legacy_modes_are_no_mode() {
        let mut cache = AgentCache::new("fp");
        cache.protocol_version = Some(1);
        cache.absorb_session(&pi_session());
        assert!(cache.chat_options().is_empty());
        assert!(cache.modes_were_thinking_levels);
        assert_eq!(cache.mode(), None);
        assert_eq!(cache.mode_id(), None);
        assert_eq!(cache.effort().map(|e| e.id), Some("thought_level".into()));
    }

    #[test]
    fn thinking_levels_stay_no_mode_after_a_model_with_fewer_levels() {
        let mut cache = AgentCache::new("fp");
        cache.protocol_version = Some(1);
        cache.absorb_session(&pi_session());
        let narrower = json!({"configOptions": [
            select("model", "model", "openai/b", two("anthropic/a", "openai/b")),
            select("thought_level", "thought_level", "off", json!([{"value": "off", "name": "off"}])),
        ]});
        assert!(cache.absorb_config_answer(&narrower));
        assert!(cache.chat_options().is_empty());
        assert_eq!(cache.mode_id(), None);
    }

    #[test]
    fn legacy_modes_beside_an_effort_option_stay_the_mode() {
        let mut cache = AgentCache::new("fp");
        cache.protocol_version = Some(1);
        cache.absorb_session(&json!({
            "configOptions": [select("effort", "thought_level", "low", two("low", "high"))],
            "modes": {"availableModes": [{"id": "default"}, {"id": "plan"}, {"id": "acceptEdits"}],
                "currentModeId": "default"},
        }));
        let options = cache.chat_options();
        assert_eq!(ids(&cache), ["mode"]);
        assert!(options[0].permission);
        assert_eq!(cache.mode_id().as_deref(), Some("mode"));
        assert_eq!(cache.mode().map(|m| m.values.len()), Some(3));
    }

    #[test]
    fn set_option_moves_the_config_option_or_the_legacy_mode() {
        let mut cache = AgentCache::new("fp");
        cache.protocol_version = Some(1);
        cache.absorb_session(&json!({
            "configOptions": [{"id": "fast", "name": "Fast", "type": "boolean", "current_value": false}],
            "modes": {"availableModes": [{"id": "default"}, {"id": "plan"}], "current_mode_id": "default"},
        }));
        cache.set_option("fast", &OptionValue::Bool(true));
        cache.set_option("mode", &OptionValue::Text("plan".into()));
        let options = cache.chat_options();
        assert_eq!(options[0].current, Some(OptionValue::Text("plan".into())));
        assert_eq!(options[1].current, Some(OptionValue::Bool(true)));
        assert_eq!(cache.mode().and_then(|m| m.current), Some("plan".into()));
    }

    // Prevents: one option taken from the agent's last list passing for a list
    // the session sent, so that its others are "not there".
    #[test]
    fn an_option_taken_over_is_none_the_session_listed() {
        let mut shared = AgentCache::new("fp");
        shared.absorb_session(&json!({"configOptions": [
            select("effort", "thought_level", "low", two("low", "high")),
            select("mode", "mode", "auto", two("default", "auto")),
        ]}));
        let mut session = AgentCache::new("fp");
        session.take_option(&shared, "effort");
        assert!(session.effort().is_some() && !session.lists_options());
        assert!(shared.lists_options());
        // One that was missing in the session's own list changes nothing.
        let list =
            json!({"configOptions": [select("mode", "mode", "auto", two("default", "auto"))]});
        assert!(session.absorb_config_answer(&list) && session.lists_options());
        session.take_option(&shared, "effort");
        assert!(session.lists_options());
    }

    #[test]
    fn keeping_currents_keeps_the_mode_and_takes_the_list() {
        let three = json!([{"value": "default"}, {"value": "auto"}, {"value": "plan"}]);
        let mut cache = AgentCache::new("fp");
        cache.absorb_session(&json!({"configOptions": [
            select("model", "model", "a", two("a", "b")),
            select("effort", "thought_level", "low", two("low", "high")),
            select("mode", "mode", "auto", two("default", "auto")),
            {"id": "style", "name": "Style", "type": "select", "currentValue": "x", "options": two("x", "y")},
        ]}));
        let new = json!({"configOptions": [
            select("model", "model", "b", two("a", "b")),
            select("effort", "thought_level", "high", two("low", "high")),
            select("mode", "mode", "plan", three.clone()),
            {"id": "style", "name": "Style", "type": "select", "currentValue": "z", "options": two("z", "w")},
            {"id": "fast", "name": "Fast", "type": "boolean", "currentValue": true},
        ]});
        cache.keeping_currents(|c| {
            c.absorb_config_answer(&new);
        });
        assert_eq!(ids(&cache), ["mode", "style", "fast"]);
        let options = cache.chat_options();
        assert_eq!(
            options[0].kind,
            Kind::Select(option_choices(&new["configOptions"][2]))
        );
        let text = |v: &str| Some(OptionValue::Text(v.into()));
        // `auto` is still offered and stays; `x` is not, and `z` comes in.
        assert_eq!(options[0].current, text("auto"));
        assert_eq!(options[1].current, text("z"));
        assert_eq!(options[2].current, Some(OptionValue::Bool(true)));
        assert_eq!(cache.model().and_then(|m| m.current), Some("b".into()));
        assert_eq!(cache.effort().and_then(|e| e.current), Some("high".into()));
    }

    #[test]
    fn effort_falls_back_to_a_thinking_select_without_a_thought_level_option() {
        let levels = json!([{"value": "off"}, {"value": "low"}, {"value": "high"}]);
        let thinking = select("thinking", "thinking", "low", levels.clone());

        let mut alone = AgentCache::new("fp");
        alone.absorb_session(&json!({"configOptions": [thinking.clone()]}));
        assert_eq!(alone.effort().map(|e| e.id), Some("thinking".into()));
        alone.set_current(OptionKind::Effort, "high");
        assert_eq!(alone.effort().and_then(|e| e.current), Some("high".into()));

        // A `thinking` toggle is not an effort.
        let mut toggle = AgentCache::new("fp");
        toggle.absorb_session(&json!({"configOptions": [
            {"id": "thinking", "name": "Thinking", "category": "thinking", "type": "boolean", "currentValue": true}
        ]}));
        assert_eq!(toggle.effort(), None);
        toggle.set_current(OptionKind::Effort, "high");
        assert_eq!(toggle.config_options[0]["currentValue"], true);

        // A `thinking` select with no effort level but `off` is not an effort either.
        for values in [
            json!([{"value": "auto"}, {"value": "on"}, {"value": "off"}]),
            json!([{"value": "enabled"}, {"value": "disabled"}]),
        ] {
            let mut switch = AgentCache::new("fp");
            switch.absorb_session(
                &json!({"configOptions": [select("thinking", "thinking", "off", values.clone())]}),
            );
            assert_eq!(switch.effort(), None, "{values}");
        }

        // A `thought_level` option wins, by category or by id, and only it moves.
        for (id, category) in [("effort", "thought_level"), ("thought_level", "other")] {
            let mut both = AgentCache::new("fp");
            both.absorb_session(&json!({"configOptions": [
                thinking.clone(),
                select(id, category, "low", levels.clone()),
            ]}));
            assert_eq!(both.effort().map(|e| e.id), Some(id.into()));
            both.set_current(OptionKind::Effort, "high");
            assert_eq!(both.effort().and_then(|e| e.current), Some("high".into()));
            assert_eq!(both.config_options[0]["currentValue"], "low");
        }
    }

    #[test]
    fn sign_in_detail_names_settings_and_a_method_it_can_run() {
        let detail = |methods| with_methods(methods).sign_in_detail("fake", &[]);
        assert_eq!(detail(json!([])), "Sign in to the agent in a terminal");
        assert_eq!(
            detail(json!([{"id": "login", "name": "Login with opencode"}])),
            "Sign in from this harness's settings (Login with opencode)"
        );
        // A key is not asked for there, so its words are not the hint.
        let key = json!({"id": "key", "name": "API key", "description": "Use a key", "_meta": {"api-key": {}}});
        assert_eq!(
            detail(
                json!([key, {"id": "login", "name": "Log in", "description": "Use\nyour account"}])
            ),
            "Sign in from this harness's settings (Use your account)"
        );
        assert_eq!(detail(json!([key])), "Use a key");
        assert_eq!(
            detail(json!([{"id": "key", "name": "API key", "type": "env_var"}])),
            "Sign in: API key"
        );
    }

    fn with_methods(methods: Value) -> AgentCache {
        let mut cache = AgentCache::new("fp");
        cache.auth_methods = serde_json::from_value(methods).unwrap();
        cache
    }

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    /// What a signed-out agent says of a terminal method that runs `line`.
    fn run(line: &str) -> String {
        if cfg!(unix) {
            format!("Sign in from this harness's settings, or run `{line}` in a terminal")
        } else {
            format!("Run `{line}` in a terminal")
        }
    }

    #[test]
    fn sign_in_detail_prefers_a_terminal_method_run_with_the_agents_command() {
        let cache = with_methods(json!([
            {"id": "c", "name": "Console", "description": "Use Console"},
            {"id": "subscription-login", "name": "Subscription", "type": "terminal",
             "args": ["--cli", "auth", "login", "--subscription"]},
        ]));
        let args = strings(&["-y", "@example/agent-acp"]);
        assert_eq!(
            cache.sign_in_detail("npx", &args),
            run("npx -y @example/agent-acp --cli auth login --subscription")
        );
    }

    #[test]
    fn sign_in_detail_quotes_words_a_shell_would_split() {
        let cache = with_methods(json!([{"id": "t", "type": "terminal", "args": ["it's", ""]}]));
        assert_eq!(
            cache.sign_in_detail("/opt/my agent/acp", &[]),
            run(r"'/opt/my agent/acp' 'it'\''s' ''")
        );
    }

    #[test]
    fn a_terminal_methods_description_follows_its_command() {
        let method = |description: &str| {
            with_methods(json!([{"id": "t", "type": "terminal", "args": ["--cli"], "description": description}]))
                .sign_in_detail("example-agent-acp", &[])
        };
        assert_eq!(
            method("Run `example /login` in the terminal"),
            format!(
                "{} (Run `example /login` in the terminal)",
                run("example-agent-acp --cli")
            )
        );
        assert_eq!(method("  "), run("example-agent-acp --cli"));

        let long = format!("{}\n{}", "a".repeat(100), "b".repeat(199));
        let shown = format!("{} {}", "a".repeat(100), "b".repeat(99));
        assert_eq!(shown.chars().count(), 200);
        assert_eq!(
            method(&long),
            format!("{} ({shown})", run("example-agent-acp --cli"))
        );
    }

    #[test]
    fn a_terminal_method_that_cannot_be_shown_falls_back() {
        let first = json!({"id": "c", "name": "Console", "description": "Use Console"});
        let terminal = |args: Value| json!({"id": "t", "type": "terminal", "args": args});
        for unusable in [
            terminal(json!([1])),
            terminal(json!(["--cli", "\n"])),
            // "fake" and one space leave 296 characters: a line of 301.
            terminal(json!(["x".repeat(296)])),
        ] {
            let cache = with_methods(json!([first, unusable]));
            assert_eq!(
                cache.sign_in_detail("fake", &[]),
                "Sign in from this harness's settings (Use Console)",
                "{unusable}"
            );
        }
        // 300 characters is still shown.
        let cache = with_methods(json!([first, terminal(json!(["x".repeat(295)]))]));
        let shown = run(&format!("fake {}", "x".repeat(295)));
        assert_eq!(cache.sign_in_detail("fake", &[]), shown);
    }

    #[test]
    fn a_terminal_method_the_app_cannot_run_names_only_its_command() {
        for method in [
            json!({"id": "t", "type": "terminal", "env": "A=1"}),
            json!({"type": "terminal"}),
        ] {
            let cache = with_methods(json!([method]));
            assert_eq!(
                cache.sign_in_detail("fake", &[]),
                "Run `fake` in a terminal",
                "{method}"
            );
        }
    }

    #[test]
    fn of_two_model_options_the_one_called_model_is_the_model() {
        let select = |id: &str, values: &[&str]| {
            let options: Vec<Value> = values
                .iter()
                .map(|v| json!({"value": v, "name": v}))
                .collect();
            json!({"id": id, "name": id, "category": "model", "type": "select",
                "currentValue": values[0], "options": options})
        };
        let mut cache = AgentCache::new("x");
        let options = [
            select("provider", &["gateway", "codex"]),
            select("model", &["small", "large"]),
        ];
        cache.absorb_update(
            &json!({"sessionUpdate": "config_option_update", "configOptions": options}),
        );
        assert_eq!(cache.model().unwrap().current.as_deref(), Some("small"));
        // The other one is an option of the chat's.
        let ids: Vec<String> = cache.chat_options().into_iter().map(|o| o.id).collect();
        assert_eq!(ids, ["provider"]);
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
