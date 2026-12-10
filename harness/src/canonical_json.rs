//! Key-sorted JSON for digests.
//!
//! serde_json's `preserve_order` keeps object keys in the order their author
//! wrote them, so schemas and examples reach the model as their worker
//! declared them (`path` before a long `content`). Digests must not depend on
//! that order: [`Sorted`] serializes a [`Value`] with every object's keys
//! sorted, streaming and without cloning, giving the same bytes the
//! BTreeMap-backed `Map` produced before.

use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};
use serde_json::Value;

/// Serializes the wrapped value with object keys sorted at every depth.
pub struct Sorted<'a>(pub &'a Value);

impl Serialize for Sorted<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Value::Object(map) => {
                let mut entries: Vec<_> = map.iter().collect();
                entries.sort_unstable_by(|a, b| a.0.cmp(b.0));
                let mut out = serializer.serialize_map(Some(entries.len()))?;
                for (key, value) in entries {
                    out.serialize_entry(key, &Sorted(value))?;
                }
                out.end()
            }
            Value::Array(items) => {
                let mut out = serializer.serialize_seq(Some(items.len()))?;
                for item in items {
                    out.serialize_element(&Sorted(item))?;
                }
                out.end()
            }
            other => other.serialize(serializer),
        }
    }
}

/// Compact key-sorted JSON text of `value`.
pub fn to_string(value: &Value) -> String {
    serde_json::to_string(&Sorted(value)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_sorted_at_every_depth_regardless_of_insertion_order() {
        let a: Value = serde_json::from_str(
            r#"{"path":"p","ops":[{"op":"insert","at_line":1}],"b":{"z":1,"a":2}}"#,
        )
        .unwrap();
        let b: Value = serde_json::from_str(
            r#"{"b":{"a":2,"z":1},"ops":[{"at_line":1,"op":"insert"}],"path":"p"}"#,
        )
        .unwrap();
        let expected = r#"{"b":{"a":2,"z":1},"ops":[{"at_line":1,"op":"insert"}],"path":"p"}"#;
        assert_eq!(to_string(&a), expected);
        assert_eq!(to_string(&b), expected);
        // Plain serialization keeps the declared order (preserve_order).
        assert!(a.to_string().starts_with(r#"{"path":"p""#));
    }
}
