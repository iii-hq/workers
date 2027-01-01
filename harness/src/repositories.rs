//! What a merge starts with, for every project and for one:
//! `repositories` in the Chat settings (`harness::chat-settings::get|set`) and
//! in a project's record (`harness::projects::create|update`).
//! `harness::repositories::settings` reads the two together.
//!
//! Both are objects with the same fields. One that is missing in a project
//! follows the Chat setting. `null` takes a stored one away, and a field a
//! later harness stored stays as it was written.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::error::HarnessError;

/// How a pull request goes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

/// The Chat setting, with every field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RepositoriesConfig {
    /// The lines agents put about themselves into a merge or squash message
    /// are taken out.
    #[serde(default = "yes")]
    pub remove_agent_credits: bool,
    /// The method a merge starts with. `null`: the one last chosen on the
    /// device.
    #[serde(default)]
    #[schemars(required, schema_with = "Option::<MergeMethod>::json_schema")]
    pub merge_method: Option<MergeMethod>,
}

fn yes() -> bool {
    true
}

impl Default for RepositoriesConfig {
    fn default() -> Self {
        Self {
            remove_agent_credits: true,
            merge_method: None,
        }
    }
}

impl RepositoriesConfig {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Read field by field: one this harness cannot read is as usual.
    pub fn from_stored(stored: &Value) -> Self {
        Self::default().with_overrides(stored).unwrap_or_default()
    }

    /// A project with no settings of its own has no say in a disagreement.
    pub(crate) fn with_overrides(&self, stored: &Value) -> Option<Self> {
        let credits = stored["remove_agent_credits"].as_bool();
        let method = serde_json::from_value::<MergeMethod>(stored["merge_method"].clone()).ok();
        (credits.is_some() || method.is_some()).then_some(Self {
            remove_agent_credits: credits.unwrap_or(self.remove_agent_credits),
            merge_method: method.or(self.merge_method),
        })
    }

    pub(crate) fn agreed(&self, a: &Self, b: &Self) -> Self {
        Self {
            remove_agent_credits: if a.remove_agent_credits == b.remove_agent_credits {
                a.remove_agent_credits
            } else {
                self.remove_agent_credits
            },
            merge_method: if a.merge_method == b.merge_method {
                a.merge_method
            } else {
                self.merge_method
            },
        }
    }
}

fn refused(field: &str, message: &str, value: &Value) -> HarnessError {
    HarnessError::rejected(
        "bad_setting",
        message,
        json!({ "field": field, "value": value }),
    )
}

/// `stored` with `patch` on it; `null` when nothing is left. Used for the Chat
/// setting and for a project alike.
pub fn merged(stored: &Value, patch: &Value) -> Result<Value, HarnessError> {
    let changes = patch.as_object().ok_or_else(|| {
        refused(
            "repositories",
            "The repository settings are an object, { remove_agent_credits, merge_method }.",
            patch,
        )
    })?;
    let mut settings: Map<String, Value> = stored.as_object().cloned().unwrap_or_default();
    for (field, value) in changes {
        let is_known = match field.as_str() {
            "merge_method" => serde_json::from_value::<Option<MergeMethod>>(value.clone()).is_ok(),
            "remove_agent_credits" => value.is_boolean() || value.is_null(),
            _ => {
                return Err(refused(
                    &format!("repositories.{field}"),
                    &format!("Unknown repository setting `{field}`."),
                    value,
                ));
            }
        };
        if !is_known {
            return Err(refused(
                &format!("repositories.{field}"),
                "The merge method is merge, squash or rebase, removing agent credits true or false, and either null.",
                value,
            ));
        }
        if value.is_null() {
            settings.remove(field);
        } else {
            settings.insert(field.clone(), value.clone());
        }
    }
    Ok(if settings.is_empty() {
        Value::Null
    } else {
        Value::Object(settings)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_changes_what_it_names_and_keeps_the_rest() {
        let stored = json!({ "merge_method": "squash", "later": 1 });
        assert_eq!(
            merged(&stored, &json!({ "merge_method": "rebase" })).unwrap(),
            json!({ "merge_method": "rebase", "later": 1 })
        );
        assert_eq!(merged(&stored, &json!({})).unwrap(), stored);
        assert_eq!(
            merged(&stored, &json!({ "merge_method": null })).unwrap(),
            json!({ "later": 1 })
        );
        let one = json!({ "merge_method": "merge" });
        assert_eq!(
            merged(&one, &json!({ "merge_method": null })).unwrap(),
            Value::Null
        );
    }

    #[test]
    fn refuses_what_it_does_not_know() {
        for (patch, field) in [
            (json!("squash"), "repositories"),
            (
                json!({ "merge_method": "octopus" }),
                "repositories.merge_method",
            ),
            (json!({ "merge_method": true }), "repositories.merge_method"),
            (
                json!({ "remove_agent_credits": "yes" }),
                "repositories.remove_agent_credits",
            ),
            (json!({ "colour": "red" }), "repositories.colour"),
        ] {
            let error = merged(&Value::Null, &patch).unwrap_err().to_string();
            assert!(
                error.contains("bad_setting") && error.contains(field),
                "{error}"
            );
        }
    }

    #[test]
    fn reads_a_stored_value_it_cannot_use_as_unset() {
        let read = |stored| RepositoriesConfig::from_stored(&stored).merge_method;
        assert_eq!(
            read(json!({ "merge_method": "rebase" })),
            Some(MergeMethod::Rebase)
        );
        assert_eq!(read(json!({ "merge_method": "octopus" })), None);
        assert_eq!(read(json!("odd")), None);
        assert_eq!(read(Value::Null), None);
    }

    #[test]
    fn agent_credits_go_until_somebody_keeps_them() {
        let read = |stored| RepositoriesConfig::from_stored(&stored).remove_agent_credits;
        assert!(read(Value::Null) && read(json!({ "remove_agent_credits": 0 })));
        let kept = merged(&Value::Null, &json!({ "remove_agent_credits": false })).unwrap();
        assert!(!read(kept.clone()));
        let again = merged(&kept, &json!({ "remove_agent_credits": null })).unwrap();
        assert_eq!(again, Value::Null);
    }
}
