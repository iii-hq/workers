//! The settings behind [`super`]: the Chat setting `new_chats` and a project's,
//! as they are sent, checked and stored.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::error::HarnessError;
use crate::functions::harnesses;
use crate::functions::model_options::{ModelOptionPick, PickValue};
use crate::projects::Project;

/// The project record's field, and the Chat setting's.
pub const FIELD: &str = "new_chats";

const MAX_MODEL_CHARS: usize = 200;
const MAX_OPTIONS: usize = 16;
const MAX_OPTION_CHARS: usize = 64;

/// A model as a person picks it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Selection {
    /// The harness that runs the chat, an id of `harness::harnesses::list`.
    pub harness: String,
    /// `"<provider>::<id>"` of a row of that harness's models. Not checked
    /// against them: a model can be offline.
    pub model: String,
    /// What was picked from the model's `option_descriptors`; one left out is
    /// at the model's default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<ModelOptionPick>,
}

impl Selection {
    /// The provider and the id of [`Self::model`].
    pub(crate) fn route(&self) -> (&str, &str) {
        self.model.split_once("::").unwrap_or(("", &self.model))
    }
}

/// The Chat setting `new_chats`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NewChats {
    /// What a new chat starts with, unless its project has its own; `null`
    /// when nobody set one.
    #[serde(default)]
    pub default: Option<Selection>,
}

impl NewChats {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The stored value. One this harness cannot read is left unset with a
    /// warning.
    pub fn from_stored(value: &Value) -> Self {
        let stored = value.get("default").filter(|stored| !stored.is_null());
        let read = |stored| {
            validate(stored)
                .inspect_err(|error| tracing::warn!(%error, "unreadable new_chats; left unset"))
                .ok()
        };
        Self {
            default: stored.and_then(read),
        }
    }
}

fn refuse(field: &str, why: &str, value: &Value) -> HarnessError {
    HarnessError::rejected(
        "bad_setting",
        format!("Choose a model for new chats: {why}."),
        json!({ "field": format!("{FIELD}.{field}"), "value": value }),
    )
}

/// A selection as it may be stored.
pub fn validate(value: &Value) -> Result<Selection, HarnessError> {
    let refuse = |why: &str| refuse("default", why, value);
    let picked: Selection = serde_json::from_value(value.clone())
        .map_err(|_| refuse("send { harness, model, options }"))?;
    if !harnesses::is_harness_id(&picked.harness) {
        return Err(refuse("the harness is an id of harness::harnesses::list"));
    }
    let parts: Vec<&str> = picked.model.split("::").collect();
    if parts.len() != 2 || parts.iter().any(|part| part.trim().is_empty()) {
        return Err(refuse("the model is \"<provider>::<id>\""));
    }
    if picked.model.chars().count() > MAX_MODEL_CHARS {
        return Err(refuse("the model is over 200 characters"));
    }
    let word = |word: &str| !word.trim().is_empty() && word.chars().count() <= MAX_OPTION_CHARS;
    let fine = |pick: &ModelOptionPick| {
        let once = picked.options.iter().filter(|other| other.id == pick.id);
        let value = match &pick.value {
            PickValue::Switch(_) => true,
            PickValue::Choice(choice) => word(choice),
        };
        word(&pick.id) && value && once.count() == 1
    };
    if picked.options.len() > MAX_OPTIONS || !picked.options.iter().all(fine) {
        return Err(refuse("each option is { id, value }, named once"));
    }
    Ok(picked)
}

/// Merges a `new_chats` patch into the chat entry: a key left out stays,
/// `null` clears it.
pub fn merge(chat: &mut Map<String, Value>, patch: &Value) -> Result<(), HarnessError> {
    let changes = patch
        .as_object()
        .ok_or_else(|| refuse("default", "send { default }", patch))?;
    let stored = chat.get(FIELD).and_then(Value::as_object);
    let mut merged = stored.cloned().unwrap_or_default();
    for (field, value) in changes {
        match (field.as_str(), value) {
            ("default", Value::Null) => {
                merged.remove(field);
            }
            ("default", value) => {
                merged.insert(field.clone(), json!(validate(value)?));
            }
            (other, value) => return Err(refuse(other, "unknown field", value)),
        }
    }
    match merged.is_empty() {
        true => chat.remove(FIELD),
        false => chat.insert(FIELD.into(), Value::Object(merged)),
    };
    Ok(())
}

pub fn default_project_setting() -> Value {
    json!({ "mode": "inherit" })
}

/// A project's setting as it is stored: `{mode: "inherit"}` or
/// `{mode: "set", default}`.
pub fn validate_project_setting(value: &Value) -> Result<Value, HarnessError> {
    match value.get("mode").and_then(Value::as_str) {
        Some("inherit") => Ok(default_project_setting()),
        Some("set") => {
            let default = validate(value.get("default").unwrap_or(&Value::Null))?;
            Ok(json!({ "mode": "set", "default": default }))
        }
        _ => Err(refuse(
            "mode",
            "a project has { mode: \"inherit\" } or { mode: \"set\", default }",
            value,
        )),
    }
}

/// The project's own default, `None` when it inherits. `Err` for a value this
/// harness cannot read.
pub(crate) fn own_default(project: &Project) -> Option<Result<Selection, HarnessError>> {
    match validate_project_setting(&project.new_chats) {
        Ok(setting) => setting.get("default").map(validate),
        Err(error) => Some(Err(error)),
    }
}
