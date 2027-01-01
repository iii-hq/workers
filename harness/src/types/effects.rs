//! What a conversation may do, by effect: read, write, delete, connect to. The engine holds each call
//! to it, with everything the call leads to (`engine::fx::call`).

use schemars::JsonSchema;
use schemars::r#gen::SchemaGenerator;
use schemars::schema::Schema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};

/// The function that calls another one within effect sets.
const CALL_WITHIN: &str = "engine::fx::call";

/// Lists of effect sets. A call is within one list when it is within one of its sets, and it must
/// be within every list: a sub-agent has its parent's beside its own.
///
/// Written as the sets of one list, `[{ name, grade, effects }]`, or as a list of such lists.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EffectLimits(Vec<Vec<Value>>);

impl EffectLimits {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Holds to `others` too.
    pub fn add(&mut self, others: &Self) {
        for sets in &others.0 {
            if !self.0.contains(sets) {
                self.0.push(sets.clone());
            }
        }
    }

    /// Whether whoever is within these is within `others` too, because they are among them.
    pub fn include(&self, others: &Self) -> bool {
        others.0.iter().all(|sets| self.0.contains(sets))
    }

    /// The call to make for `function_id`: itself without limits, else through the engine's own
    /// function, which refuses it (`FX_DENIED`) before anything runs. An engine that has no such
    /// function answers so, and then nothing runs either.
    pub fn call(&self, namespace: &str, function_id: &str, payload: Value) -> (String, Value) {
        self.0
            .iter()
            .fold((function_id.to_string(), payload), |inner, sets| {
                let mut call = json!({
                    "function_id": inner.0, "payload": inner.1, "allowed_effects": sets,
                });
                // The engine's own one is in its default namespace.
                if inner.0 != CALL_WITHIN {
                    call["namespace"] = json!(namespace);
                }
                (CALL_WITHIN.to_string(), call)
            })
    }
}

impl Serialize for EffectLimits {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0.as_slice() {
            [sets] => sets.serialize(serializer),
            lists => lists.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for EffectLimits {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let items = Vec::<Value>::deserialize(deserializer)?;
        if items.is_empty() {
            return Ok(Self::default());
        }
        let lists: Option<Vec<Vec<Value>>> = if items.iter().all(Value::is_object) {
            Some(vec![items])
        } else {
            let list = |item: &Value| item.as_array().filter(|sets| !sets.is_empty()).cloned();
            items.iter().map(list).collect()
        };
        lists
            .filter(|lists| lists.iter().flatten().all(Value::is_object))
            .map(Self)
            .ok_or_else(|| {
                serde::de::Error::custom(
                    "`allowed_effects` is a list of effect sets ({ name, grade, effects }), or a \
                     list of such lists",
                )
            })
    }
}

impl JsonSchema for EffectLimits {
    fn schema_name() -> String {
        "EffectLimits".into()
    }

    fn is_referenceable() -> bool {
        false
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let grant = json!({ "anyOf": [
            { "const": "all" }, { "type": "array", "items": { "type": "string" } }
        ]});
        serde_json::from_value(json!({
            "type": "array",
            "items": {
                "type": "object",
                "required": ["name", "grade", "effects"],
                "properties": {
                    "name": { "type": "string" },
                    "grade": { "enum": ["self-declared", "declared", "confirmed", "enforced", "proven"] },
                    "effects": { "type": "object", "properties": {
                        "read": grant, "write": grant, "delete": grant, "connects": grant,
                        "io": { "const": true }
                    }},
                    "unknown": grant
                }
            }
        }))
        .expect("a schema")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(value: Value) -> EffectLimits {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_call_is_within_every_list() {
        let look = json!([{ "name": "look", "grade": "confirmed", "effects": { "read": "all" } }]);
        let orders = json!([{ "name": "orders", "grade": "confirmed", "effects": { "read": ["orders:Order"] } }]);
        let none = EffectLimits::default();
        assert_eq!(
            none.call("shop", "orders::get", json!(1)),
            ("orders::get".to_string(), json!(1))
        );
        let mut child = limits(orders.clone());
        let parent = limits(look.clone());
        child.add(&parent);
        child.add(&parent);
        assert!(child.include(&parent) && !parent.include(&child));
        assert!(parent.include(&none));
        assert_eq!(serde_json::to_value(&parent).unwrap(), look);
        assert_eq!(limits(serde_json::to_value(&child).unwrap()), child);
        let (id, payload) = child.call("shop", "orders::get", json!({ "id": 1 }));
        assert_eq!(id, CALL_WITHIN);
        assert_eq!(
            payload,
            json!({
                "function_id": CALL_WITHIN, "allowed_effects": look,
                "payload": {
                    "function_id": "orders::get", "namespace": "shop",
                    "allowed_effects": orders, "payload": { "id": 1 },
                },
            })
        );
    }

    #[test]
    fn what_is_no_list_of_sets_is_a_mistake() {
        for bad in [
            json!("all"),
            json!([1]),
            json!([[], []]),
            json!([[1]]),
            json!([{}, []]),
        ] {
            assert!(serde_json::from_value::<EffectLimits>(bad).is_err());
        }
        assert!(limits(json!([])).is_empty());
    }
}
