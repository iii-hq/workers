use serde::Deserialize;

use super::{IIIClient, Value, call_configuration_with_retry, json, parts::register_own};

/// Marks the entries below as the console's own, for its Settings.
const MARK: &str = "personal";

/// What agents changed and the person can still undo: written by
/// `ade::settings::set`, and by the page after Undo or Keep.
const BY_AGENT: &str = "console-settings-by-agent";
const BY_AGENT_MARK: &str = "personal-by-agent";

/// The page reads the same list (`personal-setting.ts`): what each setting is
/// called and what it can be stands once.
const LIST: &str = include_str!("../../web/src/lib/personal/settings.json");

#[derive(Deserialize)]
struct List {
    settings: Vec<Setting>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Setting {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) description: String,
    /// What counts while nothing was chosen.
    pub(crate) default: Value,
    /// Whether an agent may change it when the person asks.
    #[serde(default)]
    pub(crate) agent: bool,
    #[serde(default)]
    pub(crate) unit: Option<String>,
    #[serde(flatten)]
    pub(crate) can_be: CanBe,
}

impl Setting {
    pub(crate) fn takes(&self, value: &Value) -> bool {
        match &self.can_be {
            CanBe::OneOf { values } => values.contains(value),
            CanBe::Between { from, to } => value
                .as_i64()
                .is_some_and(|value| (*from..=*to).contains(&value)),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum CanBe {
    OneOf { values: Vec<Value> },
    Between { from: i64, to: i64 },
}

pub(crate) fn list() -> Vec<Setting> {
    serde_json::from_str::<List>(LIST)
        .expect("settings.json is part of this program, and a test reads it")
        .settings
}

// One entry per setting, so two devices can change different ones at once.
// `null` is "nothing chosen": a better default later still reaches everybody
// who never chose.
fn entries() -> Vec<Value> {
    list()
        .into_iter()
        .map(|setting| {
            let schema = match setting.can_be {
                CanBe::OneOf { mut values } => {
                    values.push(Value::Null);
                    json!({ "enum": values, "default": null })
                }
                CanBe::Between { from, to } => json!({
                    "type": ["integer", "null"],
                    "minimum": from,
                    "maximum": to,
                    "default": null
                }),
            };
            json!({
                "id": setting.id,
                "name": setting.name,
                "description": format!(
                    "{} The same in all browsers on this engine; null while nothing was chosen. Set in General settings.",
                    setting.description
                ),
                "initial_value": null,
                "metadata": { "iii_console": MARK },
                "schema": schema
            })
        })
        .collect()
}

fn by_agent_entry() -> Value {
    let value = json!({ "type": ["string", "integer", "boolean", "null"], "maxLength": 100 });
    json!({
        "id": BY_AGENT,
        "name": "Settings changed by agents",
        "description": "What agents changed in the person's settings, each with what it was before, until the person presses Undo or Keep. Kept by the ADE.",
        "initial_value": null,
        "metadata": { "iii_console": BY_AGENT_MARK },
        "schema": {
            "type": ["array", "null"],
            "maxItems": 64,
            "items": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "maxLength": 100 },
                    "was": value,
                    "now": value,
                    "session_id": { "type": "string", "maxLength": 200 }
                },
                "required": ["id", "was", "now"],
                "additionalProperties": false
            },
            "default": null
        }
    })
}

pub async fn register_personal(iii: &IIIClient) -> Result<(), String> {
    register_own(iii, MARK, entries()).await?;
    register_own(iii, BY_AGENT_MARK, vec![by_agent_entry()]).await
}

async fn stored(iii: &IIIClient, id: &str) -> Result<Value, String> {
    let entry =
        call_configuration_with_retry(iii, "configuration::get", json!({ "id": id, "raw": true }))
            .await?;
    Ok(entry["value"].clone())
}

pub(crate) async fn store(iii: &IIIClient, id: &str, value: &Value) -> Result<(), String> {
    call_configuration_with_retry(
        iii,
        "configuration::set",
        json!({ "id": id, "value": value }),
    )
    .await
    .map(|_| ())
}

/// The settings an agent may change with what was chosen for each, `null` for
/// nothing. One whose entry belongs to another worker isn't among them, and
/// without a place of our own for what can be undone there are none at all.
pub(crate) async fn for_agents(iii: &IIIClient) -> Result<Vec<(Setting, Value)>, String> {
    let registered = call_configuration_with_retry(iii, "configuration::list", json!({})).await?;
    let ours = |id: &str, mark: &str| {
        registered["configurations"]
            .as_array()
            .is_some_and(|entries| {
                entries
                    .iter()
                    .any(|entry| entry["id"] == id && entry["metadata"]["iii_console"] == mark)
            })
    };
    if !ours(BY_AGENT, BY_AGENT_MARK) {
        return Err(format!("the entry {BY_AGENT} isn't the console's"));
    }
    let mut all = Vec::new();
    for setting in list() {
        if setting.agent && ours(&setting.id, MARK) {
            let value = stored(iii, &setting.id).await?;
            let chosen = if setting.takes(&value) {
                value
            } else {
                Value::Null
            };
            all.push((setting, chosen));
        }
    }
    Ok(all)
}

pub(crate) async fn changed_by_agents(iii: &IIIClient) -> Result<Value, String> {
    stored(iii, BY_AGENT).await
}

pub(crate) async fn keep_changed_by_agents(iii: &IIIClient, all: &Value) -> Result<(), String> {
    store(iii, BY_AGENT, all).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_has_an_entry_that_starts_without_a_choice() {
        let entries = entries();
        assert_eq!(entries.len(), list().len());
        for entry in &entries {
            let id = entry["id"].as_str().unwrap();
            assert!(id.starts_with("console-"), "{id}");
            assert_eq!(entry["initial_value"], Value::Null);
            assert_eq!(entry["metadata"]["iii_console"], MARK);
        }
    }

    #[test]
    fn says_what_a_setting_can_be() {
        let schema = |id: &str| {
            entries()
                .into_iter()
                .find(|entry| entry["id"] == id)
                .unwrap_or_else(|| panic!("{id} is missing"))["schema"]
                .clone()
        };
        assert_eq!(
            schema("console-interface-theme")["enum"],
            json!(["system", "light", "dark", null])
        );
        assert_eq!(schema("console-menu-opacity")["minimum"], 40);
        assert_eq!(schema("console-menu-opacity")["maximum"], 100);
    }

    #[test]
    fn takes_what_the_list_has_and_nothing_else() {
        for setting in list() {
            assert!(setting.takes(&setting.default), "{}", setting.id);
            for wrong in [
                json!(null),
                json!({}),
                json!("url(//x)"),
                json!(60.5),
                json!(-1),
            ] {
                assert!(!setting.takes(&wrong), "{} took {wrong}", setting.id);
            }
        }
    }
}
