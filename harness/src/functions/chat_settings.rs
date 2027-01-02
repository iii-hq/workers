//! `harness::chat-settings::get|set|on-changed` (chat-projects §1.2.5): the
//! Chat settings devices show, kept in the harness's configuration entries:
//! `autocompact` in its own (`configuration::get|set {id: "harness"}`),
//! `default_model`, `claude_code`, `limits` and `worktrees` in its chat entry (`{id:
//! "harness-chat"}`, [`crate::config::ChatEntry`]), where a harness older
//! than 1.15 never reads them. `set` reads the stored entries, merges the
//! patch and writes what changed on the server, so a device never sends the
//! whole harness configuration. The configuration change then reaches every
//! harness through `configuration::on-updated`, which calls
//! `harness::chat-settings::on-changed` when these settings changed.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::config::{
    AutocompactConfig, ChatEntry, ClaudeAutoCompact, ClaudeCodeConfig, DefaultModel, LimitsConfig,
    TIDY_DAYS, WorkerConfig, WorktreesConfig,
};
use crate::deps::Deps;
use crate::error::HarnessError;

pub const GET_ID: &str = "harness::chat-settings::get";
pub const GET_DESC: &str = "Internal control-plane: the Chat settings, { descriptions: { agent_writes }, \
     autocompact: { mode: \"off\" | \"tokens\", tokens?, instructions? }, default_model: { model: \
     \"<provider>::<id>\", thinking_level } | null, titles: \"harness\", claude_code: { skip_permissions, \
     auto_compact }, limits: { carry_on }, worktrees: { new_chats, from_remote, tidy_after_days } }. `default_model` is the model new conversations start with on this engine (the harness does not \
     apply it to sends); the key is always there, null when unset. `titles` is always \"harness\": the \
     harness names a new conversation from its first message (`title_by: \"harness\"`) unless the person \
     or the agent named it, and replaces a client's provisional title (`title_by: \"client\"`). \
     `claude_code.skip_permissions` (false by default) runs the claude-code harness's Claude Code with \
     --dangerously-skip-permissions in every project that inherits it (a project's skip_permissions \
     { mode: \"on\" | \"off\" } overrides it), and `claude_code.auto_compact` says where its \
     conversations compact when no autocompact size applies: \"default\" (400,000 tokens on a 1M model, \
     unless the person's Claude Code settings name a size) or \"model_limit\"; `claude_code` is always \
     there on a harness that has it. `limits.carry_on` (false by default) makes a conversation that hit \
     its provider's usage limit carry on by itself when the limit is back; `limits` is always there on a \
     harness that has it. `descriptions.agent_writes` is always false, kept for older apps. \
     `worktrees.new_chats` (false by default) asks for a git worktree of its own for each new chat, in every \
     project that inherits it, from the remote's newest commit unless `from_remote` is false; the client \
     that starts the chat makes it (the harness does not apply it to sends: a chat that an agent, a script \
     or another worker starts with one gets none). \
     `worktrees.tidy_after_days` (null by default: never) removes worktrees made for chats that nobody \
     used for that many days, when nothing gets lost with them.";
pub const SET_ID: &str = "harness::chat-settings::set";
pub const SET_DESC: &str = "Internal control-plane: change the Chat settings with a patch, { patch: { \
     autocompact: { mode, tokens, instructions }, default_model: { model, thinking_level } \
     | null, claude_code: { skip_permissions: true | false | null, auto_compact: \"default\" | \
     \"model_limit\" | null }, limits: { carry_on: true | false | null }, \
     worktrees: { new_chats, from_remote, tidy_after_days } } }, merged into the harness \
     configuration on the server (an autocompact field set to null is removed; default_model is replaced \
     whole, null clears it; null resets a claude_code or limits field to its default). Refused with `bad_setting` (an \
     unknown mode, `tokens` mode without tokens, a default_model whose model is not \"<provider>::<id>\" \
     of up to 200 characters or whose thinking_level is empty or over 32 characters, or a claude_code \
     or limits that is not an object, holds another key or a value the field does not take; \
     `details.field` names it), `bad_tokens` (outside 20,000-2,000,000) or `bad_instructions` (over 1,000 \
     characters). An older app's `descriptions: { agent_writes }` is accepted and changes nothing. \
     tidy_after_days is 1 to 365, or null for never (`bad_setting` otherwise); a \
     number is taken from the console and the person's other apps, not from an agent (`person_only`). Answers { settings }.";
pub const ON_CHANGED_FN: &str = "harness::chat-settings::on-changed";
pub const ON_CHANGED_DESC: &str =
    "The Chat settings changed (from any device, or the harness configuration): { settings }.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChatSettings {
    /// Always `{ agent_writes: false }`: agents no longer write conversation
    /// descriptions. Still answered because older apps read it.
    pub descriptions: DescriptionsSettings,
    /// The global autocompact setting (chat-projects phase 3): `off` (the
    /// default) or `tokens`; `tokens` and `instructions` stay while off.
    #[serde(default)]
    pub autocompact: AutocompactConfig,
    /// The model new conversations start with on this engine (chat-ux
    /// W1.7). Always present: `null` when unset.
    #[schemars(required, schema_with = "Option::<DefaultModel>::json_schema")]
    pub default_model: Option<DefaultModel>,
    /// Who names a new conversation from its first message (chat-ux W3.3):
    /// always `"harness"` on this harness, not settable. The apps' probe.
    /// Always in the answer; an older harness's answer without it reads as
    /// the default.
    #[serde(default)]
    pub titles: Titles,
    /// The claude-code harness's settings (claude-code-skip-permissions §1):
    /// `skip_permissions`, false by default. Always in the answer: clients
    /// hide its controls on a harness whose answer has no `claude_code`
    /// (D8), which reads here as the default.
    #[serde(default)]
    pub claude_code: ClaudeCodeConfig,
    /// Whether new chats get a git worktree of their own, for the projects
    /// that inherit it. Always in the answer: clients hide its controls on a
    /// harness whose answer has no `worktrees`.
    #[serde(default)]
    pub worktrees: WorktreesConfig,
    /// What a conversation does at its provider's usage limit: `carry_on`,
    /// false by default. Always in the answer: clients hide its control on a
    /// harness whose answer has no `limits`, which reads here as the default.
    #[serde(default)]
    pub limits: LimitsConfig,
}

/// [`ChatSettings::titles`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Titles {
    /// The harness writes the title from the first message (`title_by: "harness"`).
    #[default]
    Harness,
}

/// [`ChatSettings::descriptions`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DescriptionsSettings {
    /// Always `false`, for older apps. `set` accepts a boolean and changes
    /// nothing.
    pub agent_writes: bool,
}

impl ChatSettings {
    pub fn of(cfg: &WorkerConfig) -> Self {
        Self {
            descriptions: DescriptionsSettings::default(),
            autocompact: cfg.autocompact.clone(),
            default_model: cfg.default_model.clone(),
            titles: Titles::Harness,
            claude_code: cfg.claude_code.clone(),
            worktrees: cfg.worktrees.clone(),
            limits: cfg.limits.clone(),
        }
    }

    /// The `on-changed` event for a configuration change from `old` to
    /// `new`: `None` when the Chat settings stayed the same.
    pub fn changed(old: &WorkerConfig, new: &WorkerConfig) -> Option<Value> {
        let settings = Self::of(new);
        (Self::of(old) != settings).then(|| json!({ "settings": settings }))
    }
}

/// Longest `default_model.model`, in characters.
const DEFAULT_MODEL_MAX_CHARS: usize = 200;
/// Longest `default_model.thinking_level`, in characters.
const THINKING_LEVEL_MAX_CHARS: usize = 32;

/// A `default_model` patch value, checked: the catalogue key
/// `"<provider>::<id>"` (two non-empty parts, up to 200 characters) and a
/// thinking level that is `null` or 1 to 32 characters. Neither is checked
/// against the catalogue: a model can be offline.
pub fn validate_default_model(value: &Value) -> Result<DefaultModel, HarnessError> {
    let refuse = |why: &str| {
        HarnessError::rejected(
            "bad_setting",
            format!("Choose a model for new conversations: {why}."),
            json!({ "field": "default_model", "default_model": value }),
        )
    };
    let picked: DefaultModel = serde_json::from_value(value.clone())
        .map_err(|_| refuse("send { model, thinking_level }"))?;
    let parts: Vec<&str> = picked.model.split("::").collect();
    if parts.len() != 2 || parts.iter().any(|part| part.trim().is_empty()) {
        return Err(refuse("the model is \"<provider>::<id>\""));
    }
    if picked.model.chars().count() > DEFAULT_MODEL_MAX_CHARS {
        return Err(refuse("the model is over 200 characters"));
    }
    if let Some(level) = &picked.thinking_level
        && (level.trim().is_empty() || level.chars().count() > THINKING_LEVEL_MAX_CHARS)
    {
        return Err(refuse("the thinking level is 1 to 32 characters, or null"));
    }
    Ok(picked)
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ChatSettingsGetRequest {}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ChatSettingsSetRequest {
    /// The settings to change; keys not named keep their value.
    #[schemars(with = "Map<String, Value>")]
    pub patch: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChatSettingsSetResponse {
    pub settings: ChatSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChatSettingsChangedEvent {
    pub settings: ChatSettings,
}

pub async fn get(
    deps: &Deps,
    _request: ChatSettingsGetRequest,
) -> Result<ChatSettings, HarnessError> {
    Ok(ChatSettings::of(&*deps.cfg().await))
}

/// The two stored entries the Chat settings live in, as written (raw, so
/// `${VAR}` placeholders stay); `null` when nothing is stored.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredSettings {
    /// The harness entry: `autocompact`.
    pub harness: Value,
    /// The chat entry: `default_model`, `claude_code`, `limits`, `worktrees`.
    pub chat: Value,
}

/// A `bad_setting` refusal of the setting at `field`.
fn bad_setting(field: &str, message: &str, value: &Value) -> HarnessError {
    HarnessError::rejected(
        "bad_setting",
        message,
        json!({ "field": field, "value": value }),
    )
}

/// Merge a `claude_code` patch into the chat entry (claude-code-skip-permissions
/// §1): `skip_permissions` takes a boolean, `null` resets it to off, and any
/// other key is refused. Off is the default and is left out of the entry
/// (with `claude_code` itself once nothing is left in it); a key a later
/// harness stored there stays.
fn merge_claude_code(chat: &mut Map<String, Value>, value: &Value) -> Result<(), HarnessError> {
    let changes = value.as_object().ok_or_else(|| {
        bad_setting(
            "claude_code",
            "The Claude Code settings are an object, { skip_permissions, auto_compact }.",
            value,
        )
    })?;
    let mut claude_code = chat
        .get("claude_code")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (field, value) in changes {
        match (field.as_str(), value) {
            ("skip_permissions", Value::Bool(true)) => {
                claude_code.insert(field.clone(), Value::Bool(true));
            }
            ("skip_permissions", Value::Bool(false) | Value::Null) => {
                claude_code.remove(field);
            }
            ("skip_permissions", _) => {
                return Err(bad_setting(
                    "claude_code.skip_permissions",
                    "Skip permission prompts is true or false.",
                    value,
                ));
            }
            ("auto_compact", Value::Null) => {
                claude_code.remove(field);
            }
            ("auto_compact", value) => {
                match serde_json::from_value::<ClaudeAutoCompact>(value.clone()) {
                    Ok(ClaudeAutoCompact::Default) => claude_code.remove(field),
                    Ok(ClaudeAutoCompact::ModelLimit) => {
                        claude_code.insert(field.clone(), value.clone())
                    }
                    Err(_) => {
                        return Err(bad_setting(
                            "claude_code.auto_compact",
                            "Claude Code compacts at \"default\" (400k) or \"model_limit\".",
                            value,
                        ));
                    }
                };
            }
            (other, _) => {
                return Err(bad_setting(
                    &format!("claude_code.{other}"),
                    &format!("Unknown Claude Code setting `{other}`."),
                    value,
                ));
            }
        }
    }
    if claude_code.is_empty() {
        chat.remove("claude_code");
    } else {
        chat.insert("claude_code".into(), Value::Object(claude_code));
    }
    Ok(())
}

/// Merge a `worktrees` patch into the chat entry: `new_chats` and
/// `from_remote` take a boolean, `tidy_after_days` a number of [`TIDY_DAYS`];
/// `null` resets one, any other key is refused.
/// The default is left out of the entry; a later harness's key stays.
fn merge_worktrees(chat: &mut Map<String, Value>, value: &Value) -> Result<(), HarnessError> {
    let refuse = || {
        HarnessError::rejected(
            "bad_setting",
            "The worktree settings are { new_chats, from_remote }, each true or false, and \
             tidy_after_days, a whole number from 1 to 365 or null.",
            json!({ "field": "worktrees", "value": value }),
        )
    };
    let changes = value.as_object().ok_or_else(refuse)?;
    let mut worktrees = chat
        .get("worktrees")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (field, value) in changes {
        let days = || u16::try_from(value.as_u64()?).ok();
        let is_default = match (field.as_str(), value) {
            ("new_chats" | "from_remote" | "tidy_after_days", Value::Null) => true,
            ("new_chats", Value::Bool(on)) => !on,
            ("from_remote", Value::Bool(on)) => *on,
            ("tidy_after_days", _) if days().is_some_and(|n| TIDY_DAYS.contains(&n)) => false,
            _ => return Err(refuse()),
        };
        if is_default {
            worktrees.remove(field);
        } else {
            worktrees.insert(field.clone(), value.clone());
        }
    }
    if worktrees.is_empty() {
        chat.remove("worktrees");
    } else {
        chat.insert("worktrees".into(), Value::Object(worktrees));
    }
    Ok(())
}

/// Merge a `limits` patch into the chat entry, as [`merge_claude_code`] does
/// its own: `carry_on` takes a boolean, `null` resets it to off, and off is
/// left out of the entry.
fn merge_limits(chat: &mut Map<String, Value>, value: &Value) -> Result<(), HarnessError> {
    let changes = value.as_object().ok_or_else(|| {
        bad_setting(
            "limits",
            "The usage limit settings are an object, { carry_on }.",
            value,
        )
    })?;
    let stored = chat.get("limits").and_then(Value::as_object);
    let mut limits = stored.cloned().unwrap_or_default();
    for (field, value) in changes {
        match (field.as_str(), value) {
            ("carry_on", Value::Bool(true)) => {
                limits.insert(field.clone(), Value::Bool(true));
            }
            ("carry_on", Value::Bool(false) | Value::Null) => {
                limits.remove(field);
            }
            ("carry_on", _) => {
                return Err(bad_setting(
                    "limits.carry_on",
                    "Carry on after a usage limit is true or false.",
                    value,
                ));
            }
            (other, _) => {
                return Err(bad_setting(
                    &format!("limits.{other}"),
                    &format!("Unknown usage limit setting `{other}`."),
                    value,
                ));
            }
        }
    }
    if limits.is_empty() {
        chat.remove("limits");
    } else {
        chat.insert("limits".into(), Value::Object(limits));
    }
    Ok(())
}

fn stored_map(stored: &Value, which: &str) -> Result<Map<String, Value>, HarnessError> {
    match stored {
        Value::Object(map) => Ok(map.clone()),
        Value::Null => Ok(Map::new()),
        _ => Err(HarnessError::Internal(format!(
            "the stored {which} configuration is not an object"
        ))),
    }
}

/// Merge `patch` into the stored entries. Only the Chat settings' keys are
/// accepted; every other key of either entry stays as written.
pub fn merge_patch(stored: &StoredSettings, patch: &Value) -> Result<StoredSettings, HarnessError> {
    let patch = patch.as_object().ok_or_else(|| {
        HarnessError::InvalidRequest("chat-settings patch must be an object".into())
    })?;
    let mut merged = stored_map(&stored.harness, "harness")?;
    let mut chat = stored_map(&stored.chat, "harness chat")?;
    for (key, value) in patch {
        match key.as_str() {
            // An older app's switch: checked as before, nothing is stored.
            "descriptions" => {
                let changes = value.as_object().ok_or_else(|| {
                    HarnessError::InvalidRequest("descriptions must be an object".into())
                })?;
                for (field, value) in changes {
                    match field.as_str() {
                        "agent_writes" if value.is_boolean() => {}
                        "agent_writes" => {
                            return Err(HarnessError::InvalidRequest(
                                "descriptions.agent_writes must be true or false".into(),
                            ));
                        }
                        other => {
                            return Err(HarnessError::InvalidRequest(format!(
                                "unknown chat setting descriptions.{other}"
                            )));
                        }
                    }
                }
            }
            "autocompact" => {
                let changes = value.as_object().ok_or_else(|| {
                    HarnessError::rejected(
                        "bad_setting",
                        "Choose a size in tokens, or off.",
                        json!({ "field": "autocompact", "autocompact": value }),
                    )
                })?;
                let mut autocompact = merged
                    .get("autocompact")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                for (field, value) in changes {
                    if value.is_null() {
                        autocompact.remove(field);
                    } else {
                        autocompact.insert(field.clone(), value.clone());
                    }
                }
                let checked = crate::autocompact::validate_global(&Value::Object(autocompact))?;
                // The default (off, no size, no instructions) is left out of
                // the stored entry, so a harness older than 1.13 still boots.
                if checked.is_default() {
                    merged.remove("autocompact");
                } else {
                    let stored = serde_json::to_value(checked).map_err(|error| {
                        HarnessError::Internal(format!("autocompact setting: {error}"))
                    })?;
                    merged.insert("autocompact".into(), stored);
                }
            }
            "default_model" if value.is_null() => {
                chat.remove("default_model");
            }
            "default_model" => {
                let checked = validate_default_model(value)?;
                let stored = serde_json::to_value(checked).map_err(|error| {
                    HarnessError::Internal(format!("default_model setting: {error}"))
                })?;
                chat.insert("default_model".into(), stored);
            }
            "claude_code" => merge_claude_code(&mut chat, value)?,
            "worktrees" => merge_worktrees(&mut chat, value)?,
            "limits" => merge_limits(&mut chat, value)?,
            other => {
                return Err(HarnessError::InvalidRequest(format!(
                    "unknown chat setting `{other}`; this harness has: autocompact, \
                     default_model, claude_code, limits, worktrees"
                )));
            }
        }
    }
    // An entry nothing was stored in stays unstored when the patch leaves it
    // empty.
    let keep = |stored: &Value, map: Map<String, Value>| {
        if stored.is_null() && map.is_empty() {
            Value::Null
        } else {
            Value::Object(map)
        }
    };
    Ok(StoredSettings {
        harness: keep(&stored.harness, merged),
        chat: keep(&stored.chat, chat),
    })
}

/// Whether a patch turns the clean-up of worktrees on, or changes its days.
/// Off is off, whoever asks for it.
fn sets_tidy_days(patch: &Value) -> bool {
    let days = patch.pointer("/worktrees/tidy_after_days");
    days.is_some_and(|days| !days.is_null())
}

/// One `set` at a time in this process: read, merge and write the entries.
static SET_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub async fn set(
    deps: &Deps,
    request: ChatSettingsSetRequest,
) -> Result<ChatSettingsSetResponse, HarnessError> {
    let client = crate::persons_client::name();
    if client.is_none() && sets_tidy_days(&request.patch) {
        return Err(HarnessError::rejected(
            "person_only",
            "Only a person sets after how many days unused worktrees are removed: this call comes \
             from an agent's turn, a program or a command. It is in the console, under Settings, \
             Chat.",
            json!({ "field": "worktrees.tidy_after_days" }),
        ));
    }
    let _gate = SET_GATE.lock().await;
    let stored = StoredSettings {
        harness: crate::configuration::read_stored(&deps.iii)
            .await
            .map_err(HarnessError::Dependency)?,
        chat: crate::configuration::read_stored_chat(&deps.iii)
            .await
            .map_err(HarnessError::Dependency)?,
    };
    let merged = merge_patch(&stored, &request.patch)?;
    let autocompact: AutocompactConfig = match merged.harness.get("autocompact") {
        Some(value) => crate::autocompact::validate_global(value)?,
        None => AutocompactConfig::default(),
    };
    let default_model = match merged.chat.get("default_model") {
        Some(Value::Null) | None => None,
        Some(value) => Some(validate_default_model(value)?),
    };
    let ChatEntry {
        claude_code,
        limits,
        worktrees,
        ..
    } = ChatEntry::from_stored(&merged.chat);
    let carried_on = ChatEntry::from_stored(&stored.chat).limits.carry_on;
    if merged.harness != stored.harness {
        crate::configuration::write_stored(&deps.iii, merged.harness)
            .await
            .map_err(HarnessError::Dependency)?;
    }
    if merged.chat != stored.chat {
        crate::configuration::write_stored_chat(&deps.iii, merged.chat)
            .await
            .map_err(HarnessError::Dependency)?;
    }
    if let Some(days) = request.patch.pointer("/worktrees/tidy_after_days") {
        let client = client.as_deref().unwrap_or("no client of the person's");
        tracing::info!(%client, %days, "the days until unused worktrees are removed were set");
    }
    // Also when it was so already: a set that failed here is sent again.
    if limits.carry_on != carried_on || request.patch.get("limits").is_some() {
        crate::limit_wait::setting_changed(deps, limits.carry_on)
            .await
            .map_err(|error| {
                HarnessError::Dependency(format!(
                    "limits.carry_on is saved, but not every waiting conversation has it yet; \
                     set it again: {error}"
                ))
            })?;
    }
    Ok(ChatSettingsSetResponse {
        settings: ChatSettings {
            descriptions: DescriptionsSettings::default(),
            autocompact,
            default_model,
            titles: Titles::Harness,
            claude_code,
            limits,
            worktrees,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The harness entry after `patch`, nothing stored in the chat entry.
    fn merge_harness(stored: &Value, patch: &Value) -> Result<Value, HarnessError> {
        let stored = StoredSettings {
            harness: stored.clone(),
            chat: Value::Null,
        };
        merge_patch(&stored, patch).map(|merged| merged.harness)
    }

    /// The chat entry after `patch`; the harness entry is left as it was.
    fn merge_chat(stored: &Value, patch: &Value) -> Result<Value, HarnessError> {
        let harness = json!({ "default_max_turns": 9 });
        let stored = StoredSettings {
            harness: harness.clone(),
            chat: stored.clone(),
        };
        merge_patch(&stored, patch).map(|merged| {
            assert_eq!(
                merged.harness, harness,
                "default_model is never in the harness entry"
            );
            merged.chat
        })
    }

    /// The configuration with `chat` as its chat entry.
    fn with_chat(chat: &Value) -> WorkerConfig {
        let mut cfg = WorkerConfig::default();
        ChatEntry::from_stored(chat).apply(&mut cfg);
        cfg
    }

    #[test]
    fn agents_never_write_descriptions_whatever_is_stored() {
        for stored in [
            json!({}),
            json!({ "descriptions": { "agent_writes": true } }),
            json!({ "descriptions": { "agent_writes": false } }),
        ] {
            let settings = ChatSettings::of(&WorkerConfig::from_json(&stored).unwrap());
            assert_eq!(
                serde_json::to_value(settings).unwrap(),
                json!({ "descriptions": { "agent_writes": false }, "autocompact": { "mode": "off" },
                        "default_model": null, "titles": "harness",
                        "claude_code": { "skip_permissions": false, "auto_compact": "default" },
                        "limits": { "carry_on": false },
                        "worktrees": { "new_chats": false, "from_remote": true,
                            "tidy_after_days": null } }),
                "{stored}"
            );
        }
    }

    /// An older app's switch is accepted, changes nothing and stores nothing;
    /// a stored key stays as written, beside another setting too.
    #[test]
    fn set_accepts_a_descriptions_patch_and_stores_nothing() {
        for stored in [
            Value::Null,
            json!({ "default_max_turns": 9 }),
            json!({ "descriptions": { "agent_writes": true } }),
            json!({ "descriptions": { "agent_writes": false } }),
        ] {
            for descriptions in [
                json!({ "agent_writes": true }),
                json!({ "agent_writes": false }),
                json!({}),
            ] {
                let patch = json!({ "descriptions": descriptions });
                assert_eq!(merge_harness(&stored, &patch).unwrap(), stored, "{patch}");
            }
        }
        let merged = merge_harness(
            &json!({ "descriptions": { "agent_writes": true } }),
            &json!({ "descriptions": { "agent_writes": false }, "autocompact": { "mode": "tokens", "tokens": 160_000 } }),
        )
        .unwrap();
        assert_eq!(
            merged,
            json!({ "descriptions": { "agent_writes": true },
                    "autocompact": { "mode": "tokens", "tokens": 160_000 } })
        );
    }

    #[test]
    fn set_merges_the_worktree_settings_into_the_chat_entry() {
        let on = merge_chat(&Value::Null, &json!({ "worktrees": { "new_chats": true } })).unwrap();
        assert_eq!(on, json!({ "worktrees": { "new_chats": true } }));
        let read = with_chat(&on).worktrees;
        assert!(read.new_chats && read.from_remote);
        let local = merge_chat(&on, &json!({ "worktrees": { "from_remote": false } })).unwrap();
        assert!(!with_chat(&local).worktrees.from_remote);
        let reset = json!({ "worktrees": { "new_chats": false, "from_remote": null } });
        assert_eq!(merge_chat(&local, &reset).unwrap(), json!({}));
        for bad in [
            json!(true),
            json!({ "new_chats": "yes" }),
            json!({ "branch": true }),
            json!({ "tidy_after_days": 0 }),
            json!({ "tidy_after_days": 366 }),
            json!({ "tidy_after_days": 7.5 }),
            json!({ "tidy_after_days": "7" }),
            json!({ "tidy_after_days": true }),
            json!({ "new_chats": 7 }),
        ] {
            let error = merge_chat(&on, &json!({ "worktrees": bad })).unwrap_err();
            assert_eq!(
                error.rejected_code().as_deref(),
                Some("bad_setting"),
                "{bad}"
            );
        }
    }

    // Prevents: worktrees that go because an agent, a worker or a command turned
    // that on in the person's place.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn only_a_person_says_after_how_many_days_worktrees_go() {
        use crate::persons_client::tests::{PAGE, call_by};
        let stack = crate::functions::ext_turn::tests::Stack::new().await;
        let code = async |who: &str, stamp: Option<Value>, worktrees: Value| {
            let request = ChatSettingsSetRequest {
                patch: json!({ "worktrees": worktrees }),
            };
            let answer = iii_sdk::scope(call_by(Some(who), stamp), set(&stack.deps, request)).await;
            answer.err().and_then(|error| error.rejected_code())
        };
        let person_only = Some("person_only".to_string());
        let days = || json!({ "tidy_after_days": 1 });
        let turn = Some(crate::clients::engine::session_stamp("s1"));
        assert_eq!(code(PAGE, turn, days()).await, person_only);
        for other in ["iii-cli:call", "some-worker"] {
            assert_eq!(code(other, None, days()).await, person_only, "{other}");
            // Off is off, and the rest is as before.
            for free in [
                json!({ "tidy_after_days": null }),
                json!({ "new_chats": true }),
            ] {
                assert_ne!(code(other, None, free).await, person_only, "{other}");
            }
        }
        assert_ne!(code(PAGE, None, days()).await, person_only);
    }

    #[test]
    fn set_says_after_how_many_days_old_worktrees_go() {
        let days = |n: Value| json!({ "worktrees": { "tidy_after_days": n } });
        let on = merge_chat(&Value::Null, &days(json!(365))).unwrap();
        assert_eq!(on, days(json!(365)));
        assert_eq!(with_chat(&on).worktrees.tidy_after_days, Some(365));
        assert_eq!(merge_chat(&on, &days(Value::Null)).unwrap(), json!({}));
        // Written by hand: as with its neighbours, the default counts.
        for unreadable in [json!(0), json!(400), json!("soon")] {
            let read = with_chat(&days(unreadable)).worktrees;
            assert_eq!(read, WorktreesConfig::default());
        }
    }

    /// The merge happens on the server: every other key of the entry stays,
    /// placeholders included.
    #[test]
    fn set_merges_only_the_named_settings() {
        let stored = json!({
            "default_max_turns": 9,
            "folders_file_path": "${III_DATA}/folders.json",
            "descriptions": { "agent_writes": true },
        });
        let merged = merge_harness(
            &stored,
            &json!({ "autocompact": { "mode": "tokens", "tokens": 160_000 } }),
        )
        .unwrap();
        assert_eq!(
            merged,
            json!({
                "default_max_turns": 9,
                "folders_file_path": "${III_DATA}/folders.json",
                "descriptions": { "agent_writes": true },
                "autocompact": { "mode": "tokens", "tokens": 160_000 },
            })
        );
        assert_eq!(merge_harness(&stored, &json!({})).unwrap(), stored);
        for bad in [
            json!({ "default_max_turns": 1 }),
            json!({ "descriptions": { "agent_writes": "no" } }),
            json!({ "descriptions": { "other": true } }),
            json!({ "descriptions": true }),
            json!([]),
        ] {
            assert!(merge_harness(&stored, &bad).is_err(), "{bad}");
        }
        // The merged value still parses as the harness configuration.
        let parsed = WorkerConfig::from_json(&merged).unwrap();
        assert_eq!(parsed.autocompact.tokens, Some(160_000));
    }

    /// The global autocompact setting merges field by field, `null` removes
    /// a field, and what is stored is the checked value.
    #[test]
    fn set_merges_and_checks_the_autocompact_setting() {
        let stored = json!({ "default_max_turns": 9 });
        let on = merge_harness(
            &stored,
            &json!({ "autocompact": { "mode": "tokens", "tokens": 160_000, "instructions": "  keep the plan  " } }),
        )
        .unwrap();
        assert_eq!(
            on,
            json!({
                "default_max_turns": 9,
                "autocompact": { "mode": "tokens", "tokens": 160_000, "instructions": "keep the plan" },
            })
        );
        // Off keeps the size and the instructions for turning it back on.
        let off = merge_harness(&on, &json!({ "autocompact": { "mode": "off" } })).unwrap();
        assert_eq!(
            off["autocompact"],
            json!({ "mode": "off", "tokens": 160_000, "instructions": "keep the plan" })
        );
        let cleared =
            merge_harness(&off, &json!({ "autocompact": { "instructions": null } })).unwrap();
        assert_eq!(
            cleared["autocompact"],
            json!({ "mode": "off", "tokens": 160_000 })
        );
        // The default (off, no size, no instructions) is not stored, so a
        // harness older than 1.13 still boots on the entry.
        let default =
            merge_harness(&cleared, &json!({ "autocompact": { "tokens": null } })).unwrap();
        assert_eq!(default, stored, "the default leaves the entry as it was");
        let never_set = merge_harness(
            &stored,
            &json!({ "autocompact": { "mode": "off", "instructions": "" } }),
        )
        .unwrap();
        assert_eq!(never_set, stored);
        // The ADE sends the whole object: `tokens` stays with `mode: "off"`
        // (inert until it is turned back on), `instructions: ""` clears.
        let whole = merge_harness(
            &on,
            &json!({ "autocompact": { "mode": "off", "tokens": 200_000, "instructions": "" } }),
        )
        .unwrap();
        assert_eq!(
            whole["autocompact"],
            json!({ "mode": "off", "tokens": 200_000 })
        );
        let parsed = WorkerConfig::from_json(&whole).unwrap();
        assert_eq!(
            crate::autocompact::global_level(&parsed.autocompact),
            crate::autocompact::Level::Off
        );
        assert_eq!(
            crate::autocompact::global_instructions(&parsed.autocompact),
            None
        );
        let back_on = merge_harness(
            &whole,
            &json!({ "autocompact": { "mode": "tokens", "tokens": 200_000 } }),
        )
        .unwrap();
        assert_eq!(
            crate::autocompact::global_level(
                &WorkerConfig::from_json(&back_on).unwrap().autocompact
            ),
            crate::autocompact::Level::Tokens(200_000)
        );
        let parsed = WorkerConfig::from_json(&on).unwrap();
        assert_eq!(parsed.autocompact.tokens, Some(160_000));
        assert_eq!(
            ChatSettings::of(&parsed).autocompact.mode,
            crate::config::AutocompactMode::Tokens
        );
        for (patch, code) in [
            (
                json!({ "autocompact": { "mode": "tokens" } }),
                "bad_setting",
            ),
            (
                json!({ "autocompact": { "mode": "inherit" } }),
                "bad_setting",
            ),
            (
                json!({ "autocompact": { "mode": "sometimes" } }),
                "bad_setting",
            ),
            (json!({ "autocompact": true }), "bad_setting"),
            (json!({ "autocompact": { "colour": "red" } }), "bad_setting"),
            (
                json!({ "autocompact": { "mode": "tokens", "tokens": 19_999 } }),
                "bad_tokens",
            ),
            (
                json!({ "autocompact": { "mode": "tokens", "tokens": 2_000_001 } }),
                "bad_tokens",
            ),
            (
                json!({ "autocompact": { "mode": "tokens", "tokens": "160k" } }),
                "bad_tokens",
            ),
            (
                json!({ "autocompact": { "instructions": "x".repeat(1_001) } }),
                "bad_instructions",
            ),
        ] {
            let error = merge_harness(&stored, &patch).unwrap_err();
            assert_eq!(error.rejected_code().as_deref(), Some(code), "{patch}");
        }
        // Exactly 1,000 characters is allowed.
        merge_harness(
            &stored,
            &json!({ "autocompact": { "instructions": "é".repeat(1_000) } }),
        )
        .unwrap();
    }

    fn haiku_low() -> Value {
        json!({ "model": "anthropic::claude-haiku-5-5", "thinking_level": "low" })
    }

    fn refused(patch: Value) -> Option<String> {
        merge_harness(&json!({}), &patch)
            .unwrap_err()
            .rejected_code()
    }

    /// The model new conversations start with is stored in the chat entry,
    /// read back by `get`, and `thinking_level` defaults to null.
    #[test]
    fn default_model_round_trip() {
        let merged = merge_chat(&Value::Null, &json!({ "default_model": haiku_low() })).unwrap();
        assert_eq!(merged, json!({ "default_model": haiku_low() }));
        let settings = ChatSettings::of(&with_chat(&merged));
        assert_eq!(
            serde_json::to_value(&settings).unwrap()["default_model"],
            haiku_low()
        );
        // Replaced whole: a level left out is null, not the old one.
        let opus = merge_chat(
            &merged,
            &json!({ "default_model": { "model": "anthropic::claude-opus-5-5" } }),
        )
        .unwrap();
        assert_eq!(
            opus["default_model"],
            json!({ "model": "anthropic::claude-opus-5-5", "thinking_level": null })
        );
        let settings = ChatSettings::of(&with_chat(&opus));
        assert_eq!(
            settings.default_model,
            Some(DefaultModel {
                model: "anthropic::claude-opus-5-5".into(),
                thinking_level: None,
            })
        );
    }

    #[test]
    fn default_model_null_clears() {
        let stored = json!({ "folder_preload": ["coder::tree"], "default_model": haiku_low() });
        let cleared = merge_chat(&stored, &json!({ "default_model": null })).unwrap();
        assert_eq!(cleared, json!({ "folder_preload": ["coder::tree"] }));
        assert_eq!(ChatSettings::of(&with_chat(&cleared)).default_model, None);
        // Clearing what was never set changes nothing.
        assert_eq!(
            merge_chat(&cleared, &json!({ "default_model": null })).unwrap(),
            cleared
        );
        assert_eq!(
            merge_chat(&Value::Null, &json!({ "default_model": null })).unwrap(),
            Value::Null
        );
    }

    /// Rollback: whatever `set` writes to the harness entry still parses
    /// with harness 1.14's `WorkerConfig` (`deny_unknown_fields`).
    #[test]
    fn what_set_writes_to_the_harness_entry_boots_harness_1_14() {
        let stored = StoredSettings {
            harness: json!({ "default_max_turns": 9, "descriptions": { "agent_writes": false } }),
            chat: Value::Null,
        };
        let merged = merge_patch(
            &stored,
            &json!({
                "descriptions": { "agent_writes": true },
                "autocompact": { "mode": "tokens", "tokens": 160_000 },
                "default_model": haiku_low(),
            }),
        )
        .unwrap();
        assert_eq!(merged.chat, json!({ "default_model": haiku_low() }));
        let old = crate::config::v1_14::WorkerConfig::from_json(&merged.harness)
            .expect("harness 1.14 boots on the harness entry");
        assert!(
            !old.descriptions.agent_writes,
            "the stored choice counts for 1.14 again"
        );
        assert_eq!(old.autocompact.tokens, Some(160_000));
    }

    #[test]
    fn default_model_rejects_bad_key() {
        for model in [
            json!("claude-haiku-5-5"),
            json!("::claude-haiku-5-5"),
            json!("anthropic::"),
            json!(" ::claude"),
            json!("anthropic::claude::haiku"),
            json!(format!("anthropic::{}", "m".repeat(190))),
            json!(42),
        ] {
            assert_eq!(
                refused(json!({ "default_model": { "model": model } })).as_deref(),
                Some("bad_setting"),
                "{model}"
            );
        }
        for bad in [
            json!({ "default_model": "anthropic::claude-haiku-5-5" }),
            json!({ "default_model": {} }),
            json!({ "default_model": { "model": "a::b", "colour": "red" } }),
        ] {
            assert_eq!(
                refused(bad.clone()).as_deref(),
                Some("bad_setting"),
                "{bad}"
            );
        }
        // Exactly 200 characters, and a model the catalogue may not list.
        let longest = format!("anthropic::{}", "m".repeat(189));
        assert_eq!(longest.chars().count(), 200);
        merge_harness(
            &json!({}),
            &json!({ "default_model": { "model": longest } }),
        )
        .unwrap();
        merge_harness(
            &json!({}),
            &json!({ "default_model": { "model": "ollama::llama3:8b" } }),
        )
        .unwrap();
    }

    #[test]
    fn default_model_rejects_empty_thinking_level() {
        for level in [json!(""), json!("  "), json!("x".repeat(33)), json!(3)] {
            assert_eq!(
                refused(json!({ "default_model": {
                    "model": "anthropic::claude-haiku-5-5", "thinking_level": level } }))
                .as_deref(),
                Some("bad_setting"),
                "{level}"
            );
        }
        for level in [json!("x".repeat(32)), json!("high"), Value::Null] {
            merge_harness(
                &json!({}),
                &json!({ "default_model": {
                    "model": "anthropic::claude-haiku-5-5", "thinking_level": level } }),
            )
            .unwrap();
        }
    }

    /// The probe: `get` always answers the key, null when unset, and the
    /// schema says so.
    #[test]
    fn get_always_has_default_model_key() {
        let unset = serde_json::to_value(ChatSettings::of(&WorkerConfig::default())).unwrap();
        assert_eq!(unset.get("default_model"), Some(&Value::Null));
        let schema = serde_json::to_value(schemars::schema_for!(ChatSettings)).unwrap();
        assert!(
            schema["required"]
                .as_array()
                .unwrap()
                .contains(&json!("default_model")),
            "{schema}"
        );
        // A settings answer without the key (an older harness) still reads.
        let old: ChatSettings = serde_json::from_value(json!({
            "descriptions": { "agent_writes": true }, "autocompact": { "mode": "off" } }))
        .unwrap();
        assert_eq!(old.default_model, None);
    }

    /// chat-ux W3.3's probe: `get` and `on-changed` always say the harness
    /// names conversations; `set` cannot change it.
    #[tokio::test]
    async fn chat_settings_get_has_titles_harness() {
        let settings = serde_json::to_value(ChatSettings::of(&WorkerConfig::default())).unwrap();
        assert_eq!(settings["titles"], "harness");
        let schema = serde_json::to_value(schemars::schema_for!(ChatSettings)).unwrap();
        assert_eq!(schema["properties"]["titles"]["default"], "harness");
        assert_eq!(
            schema["definitions"]["Titles"]["oneOf"][0]["enum"],
            json!(["harness"]),
            "{schema}"
        );
        let after = with_chat(&json!({ "default_model": haiku_low() }));
        let event = ChatSettings::changed(&WorkerConfig::default(), &after).unwrap();
        assert_eq!(event["settings"]["titles"], "harness");
        assert!(merge_harness(&json!({}), &json!({ "titles": "client" })).is_err());
        let old: ChatSettings = serde_json::from_value(json!({
            "descriptions": { "agent_writes": true }, "autocompact": { "mode": "off" },
            "default_model": null }))
        .unwrap();
        assert_eq!(old.titles, Titles::Harness);
        let deps = crate::functions::observe::tests::disconnected_deps();
        let got = get(&deps, ChatSettingsGetRequest {}).await.unwrap();
        assert_eq!(got.titles, Titles::Harness);
    }

    /// The refusal's `details.field`.
    fn refused_field(error: &HarnessError) -> Option<String> {
        let HarnessError::Rejected(wire) = error else {
            return None;
        };
        serde_json::from_str::<Value>(wire).ok()?["field"]
            .as_str()
            .map(str::to_string)
    }

    /// claude-code-skip-permissions §1: the switch is stored in the chat
    /// entry while on, read back by `get`, and off (by `false` or `null`)
    /// leaves the entry as it was before.
    #[test]
    fn skip_permissions_round_trip() {
        let stored = json!({ "default_model": haiku_low() });
        let on = merge_chat(
            &stored,
            &json!({ "claude_code": { "skip_permissions": true } }),
        )
        .unwrap();
        assert_eq!(
            on,
            json!({ "default_model": haiku_low(), "claude_code": { "skip_permissions": true } })
        );
        let settings = ChatSettings::of(&with_chat(&on));
        assert!(settings.claude_code.skip_permissions);
        assert_eq!(
            serde_json::to_value(&settings).unwrap()["claude_code"],
            json!({ "skip_permissions": true, "auto_compact": "default" })
        );
        // Sent again, nothing changes.
        assert_eq!(
            merge_chat(&on, &json!({ "claude_code": { "skip_permissions": true } })).unwrap(),
            on
        );
        for off in [json!(false), Value::Null] {
            let merged =
                merge_chat(&on, &json!({ "claude_code": { "skip_permissions": off } })).unwrap();
            assert_eq!(merged, stored, "{off}: the default is left out");
            assert!(
                !ChatSettings::of(&with_chat(&merged))
                    .claude_code
                    .skip_permissions
            );
        }
        // Nothing stored stays unstored; an empty object changes nothing.
        assert_eq!(
            merge_chat(
                &Value::Null,
                &json!({ "claude_code": { "skip_permissions": false } })
            )
            .unwrap(),
            Value::Null
        );
        assert_eq!(merge_chat(&on, &json!({ "claude_code": {} })).unwrap(), on);
        // A key a later harness stored there stays.
        let later = json!({ "claude_code": { "skip_permissions": true, "something_new": 1 } });
        assert_eq!(
            merge_chat(
                &later,
                &json!({ "claude_code": { "skip_permissions": null } })
            )
            .unwrap(),
            json!({ "claude_code": { "something_new": 1 } })
        );
        // Beside the other settings, in one patch.
        let both = merge_patch(
            &StoredSettings {
                harness: json!({ "default_max_turns": 9 }),
                chat: Value::Null,
            },
            &json!({
                "descriptions": { "agent_writes": false },
                "claude_code": { "skip_permissions": true },
            }),
        )
        .unwrap();
        assert_eq!(
            both.chat,
            json!({ "claude_code": { "skip_permissions": true } })
        );
        assert!(crate::config::v1_14::WorkerConfig::from_json(&both.harness).is_ok());
    }

    /// Only the choice that isn't the default is stored, beside the switch.
    #[test]
    fn where_claude_code_compacts_round_trips() {
        let patch = |value: Value| json!({ "claude_code": { "auto_compact": value } });
        let skip = json!({ "claude_code": { "skip_permissions": true } });
        let limit = merge_chat(&skip, &patch(json!("model_limit"))).unwrap();
        assert_eq!(
            limit,
            json!({ "claude_code": { "skip_permissions": true, "auto_compact": "model_limit" } })
        );
        let settings = ChatSettings::of(&with_chat(&limit));
        assert_eq!(
            settings.claude_code.auto_compact,
            ClaudeAutoCompact::ModelLimit
        );
        for back in [json!("default"), Value::Null] {
            assert_eq!(merge_chat(&limit, &patch(back)).unwrap(), skip);
        }
    }

    #[test]
    fn skip_permissions_refusals_name_the_field() {
        for (patch, field) in [
            (
                json!({ "claude_code": { "skip_permissions": "yes" } }),
                "claude_code.skip_permissions",
            ),
            (
                json!({ "claude_code": { "skip_permissions": 1 } }),
                "claude_code.skip_permissions",
            ),
            (
                json!({ "claude_code": { "skip_permissions": { "on": true } } }),
                "claude_code.skip_permissions",
            ),
            (
                json!({ "claude_code": { "bypass": true } }),
                "claude_code.bypass",
            ),
            (
                json!({ "claude_code": { "auto_compact": 400_000 } }),
                "claude_code.auto_compact",
            ),
            (json!({ "claude_code": true }), "claude_code"),
            (json!({ "claude_code": null }), "claude_code"),
            (json!({ "claude_code": [] }), "claude_code"),
        ] {
            let error = merge_chat(&Value::Null, &patch).unwrap_err();
            assert_eq!(
                error.rejected_code().as_deref(),
                Some("bad_setting"),
                "{patch}"
            );
            assert_eq!(refused_field(&error).as_deref(), Some(field), "{patch}");
        }
    }

    /// D8's probe: `get` and `on-changed` always carry `claude_code`, the
    /// schema lists it, and an older harness's answer without it reads as
    /// the default.
    #[tokio::test]
    async fn get_and_on_changed_always_carry_claude_code() {
        let deps = crate::functions::observe::tests::disconnected_deps();
        let got =
            serde_json::to_value(get(&deps, ChatSettingsGetRequest {}).await.unwrap()).unwrap();
        let defaults = json!({ "skip_permissions": false, "auto_compact": "default" });
        assert_eq!(got["claude_code"], defaults);
        let schema = serde_json::to_value(schemars::schema_for!(ChatSettings)).unwrap();
        assert!(schema["properties"]["claude_code"].is_object(), "{schema}");
        assert_eq!(
            schema["definitions"]["ClaudeCodeConfig"]["properties"]["skip_permissions"]["type"],
            "boolean",
            "{schema}"
        );
        let on = with_chat(&json!({ "claude_code": { "skip_permissions": true } }));
        let event = ChatSettings::changed(&WorkerConfig::default(), &on).expect("announced");
        assert_eq!(
            event["settings"]["claude_code"],
            json!({ "skip_permissions": true, "auto_compact": "default" })
        );
        let event = ChatSettings::changed(&on, &WorkerConfig::default()).expect("announced");
        assert_eq!(event["settings"]["claude_code"], defaults);
        assert_eq!(ChatSettings::changed(&on, &on.clone()), None);
        let old: ChatSettings = serde_json::from_value(json!({
            "descriptions": { "agent_writes": true }, "autocompact": { "mode": "off" },
            "default_model": null, "titles": "harness" }))
        .unwrap();
        assert!(!old.claude_code.skip_permissions);
    }

    /// The switch is stored in the chat entry while on, announced, and off
    /// (by `false` or `null`) leaves the entry as it was before.
    #[test]
    fn carry_on_after_a_usage_limit_round_trip() {
        let stored = json!({ "default_model": haiku_low() });
        let on = merge_chat(&stored, &json!({ "limits": { "carry_on": true } })).unwrap();
        assert_eq!(
            on,
            json!({ "default_model": haiku_low(), "limits": { "carry_on": true } })
        );
        let event = ChatSettings::changed(&with_chat(&stored), &with_chat(&on)).unwrap();
        assert_eq!(event["settings"]["limits"], json!({ "carry_on": true }));
        for off in [json!(false), Value::Null] {
            let merged = merge_chat(&on, &json!({ "limits": { "carry_on": off } })).unwrap();
            assert_eq!(merged, stored, "{off}: the default is left out");
        }
        for (patch, field) in [
            (json!({ "limits": { "carry_on": 1 } }), "limits.carry_on"),
            (json!({ "limits": { "wait": true } }), "limits.wait"),
            (json!({ "limits": true }), "limits"),
            (json!({ "limits": null }), "limits"),
        ] {
            let error = merge_chat(&Value::Null, &patch).unwrap_err();
            assert_eq!(error.rejected_code().as_deref(), Some("bad_setting"));
            assert_eq!(refused_field(&error).as_deref(), Some(field), "{patch}");
        }
    }

    #[test]
    fn on_changed_carries_default_model() {
        let before = WorkerConfig::default();
        let after = with_chat(&json!({ "default_model": haiku_low() }));
        let event = ChatSettings::changed(&before, &after).expect("a change is announced");
        assert_eq!(event["settings"]["default_model"], haiku_low());
        assert_eq!(event["settings"]["descriptions"]["agent_writes"], false);
        // Cleared: announced with the key, null.
        let event = ChatSettings::changed(&after, &before).unwrap();
        assert_eq!(event["settings"].get("default_model"), Some(&Value::Null));
        // Nothing the settings show changed: no event.
        let other = WorkerConfig {
            default_max_turns: 7,
            ..after.clone()
        };
        assert_eq!(ChatSettings::changed(&after, &other), None);
    }
}
