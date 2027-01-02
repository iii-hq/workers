//! The `writing` block of the router's entry, read live on every call.
use std::collections::BTreeMap;
use std::num::NonZeroUsize;

use schemars::JsonSchema;
use schemars::r#gen::{SchemaGenerator, SchemaSettings};
use schemars::schema::Schema;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::writing::kinds::{CHAT, TITLE};

/// Titles and drafts: which model writes them, and your style and rules.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
// A misspelled field must not quietly mean its default: it can be a model or a
// limit.
#[serde(default, deny_unknown_fields)]
pub struct WritingConfig {
    /// The model that writes, as `provider::model`; without the provider it is
    /// read like an entry of `small_models`. Empty picks the first model of
    /// `small_models` you have. When this model can't answer, that order takes
    /// over.
    pub model: Option<String>,
    /// How hard the model thinks: `default` leaves it to the model.
    pub thinking: Thinking,
    /// Your own rules for titles, such as "Always in English" or "Start with
    /// the customer's name". They win over the built-in rules.
    pub title_instructions: String,
    /// Your style for every text, such as "Plain words, no exclamation marks".
    pub style: String,
    /// Texts you wrote. Drafts follow their tone and length.
    #[serde(skip_serializing_if = "Vec::is_empty", deserialize_with = "examples")]
    #[schemars(schema_with = "examples_schema")]
    pub examples: Vec<String>,
    /// Words and phrases to avoid in drafts.
    #[serde(skip_serializing_if = "Vec::is_empty", deserialize_with = "never")]
    #[schemars(schema_with = "never_schema")]
    pub never: Vec<String>,
    /// Settings of one kind of text, by its id, such as `title` or `commit`.
    pub kinds: BTreeMap<String, KindSettings>,
    /// Settings of one project, repository, channel or account, by the name
    /// its callers send, such as `repo:owner/name`. They win over the ones
    /// above. A repository's name counts in any case.
    pub scopes: BTreeMap<String, ScopeSettings>,
}

/// What is left out follows the more general settings, then the worker that
/// brings the kind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct KindSettings {
    /// The model that writes this kind, as `provider::model`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// How hard the model thinks.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "optional_thinking")]
    pub thinking: Option<Thinking>,
    /// Your own rules for this kind. They win over the built-in ones.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// A text whose structure every draft follows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// The longest text, in characters. `router::title` never goes over 60.
    #[serde(skip_serializing_if = "Option::is_none")]
    // Not `usize`: the read at boot has no schema to refuse a zero. Nor one to
    // refuse a number too long for it, so the schema stops far below that.
    #[schemars(range(min = 1, max = 100_000))]
    pub max_chars: Option<NonZeroUsize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ScopeSettings {
    /// The style here, instead of the general one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// Examples for drafts here, instead of your usual ones.
    #[serde(skip_serializing_if = "Vec::is_empty", deserialize_with = "examples")]
    #[schemars(schema_with = "examples_schema")]
    pub examples: Vec<String>,
    /// More words and phrases to avoid in drafts here.
    #[serde(skip_serializing_if = "Vec::is_empty", deserialize_with = "never")]
    #[schemars(schema_with = "never_schema")]
    pub never: Vec<String>,
    /// The model that writes here, as `provider::model`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// How hard the model thinks here.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "optional_thinking")]
    pub thinking: Option<Thinking>,
    /// Settings of one kind of text here, by its id.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub kinds: BTreeMap<String, KindSettings>,
}

const EXAMPLES: (usize, usize) = (20, 1_500);
const NEVER: (usize, usize) = (100, 80);

fn list_schema((count, chars): (usize, usize)) -> Schema {
    serde_json::from_value(json!({
        "type": "array", "maxItems": count,
        "items": { "type": "string", "maxLength": chars }
    }))
    .expect("a schema for a list of texts")
}

fn examples_schema(_: &mut SchemaGenerator) -> Schema {
    list_schema(EXAMPLES)
}

fn never_schema(_: &mut SchemaGenerator) -> Schema {
    list_schema(NEVER)
}

// The read at boot has no schema, so a list over its limit is refused here too,
// like every other invalid setting: a part of it would count without a word.
fn texts<'de, D: Deserializer<'de>>(
    input: D,
    name: &str,
    (count, chars): (usize, usize),
) -> Result<Vec<String>, D::Error> {
    let list = Vec::<String>::deserialize(input)
        .map_err(|_| D::Error::custom(format!("{name}: expected a list of texts")))?;
    if list.len() > count {
        return Err(D::Error::custom(format!(
            "{name} has more than {count} entries: remove some"
        )));
    }
    if list.iter().any(|text| text.chars().count() > chars) {
        return Err(D::Error::custom(format!(
            "{name} has an entry of more than {chars} characters: shorten it"
        )));
    }
    Ok(list
        .iter()
        .map(|text| text.trim())
        .filter(|text| !text.is_empty())
        .map(String::from)
        .collect())
}

fn examples<'de, D: Deserializer<'de>>(input: D) -> Result<Vec<String>, D::Error> {
    texts(input, "examples", EXAMPLES)
}

fn never<'de, D: Deserializer<'de>>(input: D) -> Result<Vec<String>, D::Error> {
    texts(input, "never", NEVER)
}

/// The settings that count for one text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rules {
    pub model: Option<String>,
    pub thinking: Thinking,
    pub style: Option<String>,
    pub examples: Vec<String>,
    pub never: Vec<String>,
    pub instructions: Option<String>,
    pub template: Option<String>,
    pub max_chars: Option<usize>,
}

/// Replace `value` when `newer` says something. A field a form left empty
/// says nothing.
fn put(value: &mut Option<String>, newer: Option<&str>) {
    if let Some(newer) = newer.map(str::trim).filter(|newer| !newer.is_empty()) {
        *value = Some(newer.into());
    }
}

impl Rules {
    pub fn has_style(&self) -> bool {
        self.style.is_some() || !self.examples.is_empty() || !self.never.is_empty()
    }

    fn put_style(&mut self, style: Option<&str>, examples: &[String], never: &[String]) {
        put(&mut self.style, style);
        if !examples.is_empty() {
            self.examples = examples.to_vec();
        }
        for word in never {
            if !self.never.contains(word) {
                self.never.push(word.clone());
            }
        }
    }

    fn put_kind(&mut self, kind: &KindSettings) {
        put(&mut self.model, kind.model.as_deref());
        put(&mut self.instructions, kind.instructions.as_deref());
        put(&mut self.template, kind.template.as_deref());
        self.thinking = kind.thinking.unwrap_or(self.thinking);
        self.max_chars = kind.max_chars.map(NonZeroUsize::get).or(self.max_chars);
    }
}

// Plain comments on the variants keep the published schema a flat `enum`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Thinking {
    // No `thinking_level` is sent.
    Default,
    Minimal,
    #[default]
    Low,
    Medium,
    High,
    Xhigh,
}

/// An inlined enum lists its values, and schemars leaves null out of them.
fn optional_thinking(generator: &mut SchemaGenerator) -> Schema {
    let mut schema = Option::<Thinking>::json_schema(generator).into_object();
    if let Some(values) = &mut schema.enum_values {
        values.push(Value::Null);
    }
    schema.into()
}

impl Thinking {
    /// The router's `thinking_level`, or `None` for the model's own default.
    pub fn level(self) -> Option<&'static str> {
        match self {
            Self::Default => None,
            Self::Minimal => Some("minimal"),
            Self::Low => Some("low"),
            Self::Medium => Some("medium"),
            Self::High => Some("high"),
            Self::Xhigh => Some("xhigh"),
        }
    }
}

impl WritingConfig {
    /// The saved settings of a kind, outside every scope.
    pub fn kind(&self, id: &str) -> KindSettings {
        let mut kind = self.kinds.get(id).cloned().unwrap_or_default();
        if id == TITLE {
            let mut instructions = None;
            put(&mut instructions, Some(&self.title_instructions));
            put(&mut instructions, kind.instructions.as_deref());
            kind.instructions = instructions;
        }
        kind
    }

    /// The settings of one scope. Hosts don't tell the repository `Ada/App`
    /// from `ada/app`, so a `repo:` name counts in any case. Of two saved
    /// spellings the one asked for wins.
    fn scope(&self, name: &str) -> Option<&ScopeSettings> {
        let repository = |name: &str| name.strip_prefix("repo:").map(str::to_lowercase);
        self.scopes.get(name).or_else(|| {
            let wanted = repository(name)?;
            self.scopes
                .iter()
                .find(|(saved, _)| repository(saved).as_ref() == Some(&wanted))
                .map(|(_, settings)| settings)
        })
    }

    /// The settings for a text of `kind` in `scope`, which goes from general
    /// to specific. Field by field, the last scope that says something wins;
    /// words to avoid add up instead. Within one scope, its settings of the
    /// kind win. A chat's title follows the settings for titles where its
    /// own say nothing.
    pub fn rules(&self, kind: &str, scope: &[String]) -> Rules {
        let kinds = if kind == CHAT {
            vec![TITLE, CHAT]
        } else {
            vec![kind]
        };
        let mut rules = Rules {
            thinking: self.thinking,
            ..Rules::default()
        };
        put(&mut rules.model, self.model.as_deref());
        rules.put_style(Some(&self.style), &self.examples, &self.never);
        for id in &kinds {
            rules.put_kind(&self.kind(id));
        }
        for here in scope.iter().filter_map(|name| self.scope(name)) {
            put(&mut rules.model, here.model.as_deref());
            rules.put_style(here.style.as_deref(), &here.examples, &here.never);
            rules.thinking = here.thinking.unwrap_or(rules.thinking);
            for settings in kinds.iter().filter_map(|id| here.kinds.get(*id)) {
                rules.put_kind(settings);
            }
        }
        rules
    }

    pub fn from_json(value: &Value) -> Result<Self, String> {
        Self::deserialize(value).map_err(|error| {
            // serde doesn't say which field has a wrong value.
            let wrong = |(key, value): &(&String, &Value)| {
                Self::deserialize(&json!({ key.as_str(): value })).is_err()
            };
            let field = value.as_object().into_iter().flatten().find(wrong);
            let field = field.map_or(String::new(), |(key, _)| format!(".{key}"));
            format!("writing{field}: {error}")
        })
    }

    /// Without definitions of its own, to stand inside the entry's schema.
    pub fn json_schema() -> Value {
        let settings = SchemaSettings::draft07().with(|settings| {
            settings.inline_subschemas = true;
            settings.meta_schema = None;
        });
        json!(settings.into_generator().into_root_schema_for::<Self>())
    }
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
