use serde::Deserialize;

use super::{IIIClient, Value, json, parts::register_own};

/// Marks the entries below as the console's own, for its Settings.
const MARK: &str = "personal";

/// The page reads the same list (`personal-setting.ts`): what each setting is
/// called and what it can be stands once.
const LIST: &str = include_str!("../../web/src/lib/personal/settings.json");

#[derive(Deserialize)]
struct List {
    settings: Vec<Setting>,
}

#[derive(Deserialize)]
struct Setting {
    id: String,
    name: String,
    description: String,
    #[serde(flatten)]
    can_be: CanBe,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CanBe {
    OneOf { values: Vec<Value> },
    Between { from: i64, to: i64 },
}

fn list() -> Vec<Setting> {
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

pub async fn register_personal(iii: &IIIClient) -> Result<(), String> {
    register_own(iii, MARK, entries()).await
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
}
