//! One-use values: what a person types for one worker, to be read once, or a
//! saved secret they let it have once. Of that one only the name is kept here,
//! and `crate::store` reads its value when the reader comes.
//!
//! They live in `<data_dir>/once.json`, apart from the vault: never in
//! `vault.json`, `secrets::list` or `secrets::get`, and never with the worker
//! a `backend` names, where each would leave an item behind. A value is
//! sealed with the vault's master key together with what it is for, and bound
//! to its own id. The file is read again for every call, so what it says is
//! all there is: a value is handed out only once the file no longer has it.
//!
//! A request stays known after its values are gone, without them, so the same
//! `request_id` cannot be saved a second time.
pub mod file;

use std::collections::HashSet;
use std::fmt;

use schemars::JsonSchema;
use schemars::r#gen::SchemaGenerator;
use schemars::schema::Schema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::api::{OnceField, OnceSetRequest, SavedSecret};
use crate::error::SecretsError;
use crate::events::HandedOutEvent;
use crate::names::{ONCE_PREFIX, is_valid_name, is_worker_name};
use crate::secret::{REDACTED, SecretString};
use crate::store::MAX_VALUE_BYTES;

/// Requests whose time is not up, used and forgotten ones included.
pub const MAX_REQUESTS: usize = 256;
/// Requests forgotten before they were saved; see [`file`].
pub const MAX_MARKS: usize = 1_024;
pub const MAX_FIELDS: usize = 8;
pub const MAX_BOUND_TO_BYTES: usize = 16 * 1024;
pub const DEFAULT_EXPIRES_IN_S: u32 = 3_600;
pub const MAX_EXPIRES_IN_S: u32 = 86_400;

/// What a value may be used for: any JSON, compared whole. Not printed, since
/// a command line can be private.
#[derive(Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BoundTo(Value);

impl BoundTo {
    fn size(&self) -> usize {
        serde_json::to_vec(&self.0).map_or(usize::MAX, |json| Zeroizing::new(json).len())
    }

    /// Whether this, read back from the file, is what `asked` says. `asked`
    /// takes the same way through text, or a number that loses a digit there
    /// would not equal itself.
    fn is(&self, asked: &Self) -> bool {
        serde_json::to_vec(&asked.0)
            .ok()
            .and_then(|json| serde_json::from_slice::<Value>(&Zeroizing::new(json)).ok())
            .is_some_and(|asked| asked == self.0)
    }
}

impl fmt::Debug for BoundTo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

impl JsonSchema for BoundTo {
    fn is_referenceable() -> bool {
        false
    }

    fn schema_name() -> String {
        "BoundTo".to_owned()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        Value::json_schema(generator)
    }
}

/// What a field holds until its reader comes.
#[derive(Debug)]
pub enum Held {
    Value(SecretString),
    Saved(Chosen),
}

/// A saved secret as the person chose it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chosen {
    pub secret: SavedSecret,
    /// `created_at` of its record: another one saved under the name after this
    /// one was deleted is not what the person chose. A new value keeps it.
    pub created_at: String,
}

/// A one-use value on its way to its reader.
#[derive(Debug)]
pub struct Taken {
    pub value: SecretString,
    /// Saved as text that is not secret.
    pub open: bool,
    /// It was a saved secret's: what the consoles hear of it.
    pub handed_out: Option<HandedOutEvent>,
}

impl OnceSetRequest {
    /// Everything about the request itself. No message quotes any of it.
    pub(crate) fn validate(&self) -> Result<(), SecretsError> {
        let refuse = |message: String| Err(SecretsError::invalid_request(message));
        validate_request_id(&self.request_id)?;
        if !is_worker_name(&self.reader) {
            return refuse(
                "reader must be one worker name: no whitespace, 1 to 128 bytes".to_owned(),
            );
        }
        if self
            .expires_in_s
            .is_some_and(|seconds| !(1..=MAX_EXPIRES_IN_S).contains(&seconds))
        {
            return refuse(format!("expires_in_s must be 1 to {MAX_EXPIRES_IN_S}"));
        }
        if self.fields.is_empty() || self.fields.len() > MAX_FIELDS {
            return refuse(format!("fields must hold 1 to {MAX_FIELDS} values"));
        }
        let mut names = HashSet::new();
        for OnceField {
            name,
            value,
            from,
            bound_to,
            open,
        } in &self.fields
        {
            if !is_field_name(name) {
                return refuse(
                    "a field's name must match ^[A-Za-z_][A-Za-z0-9_]{0,31}$".to_owned(),
                );
            }
            if !names.insert(name) {
                return refuse("every field needs a name of its own".to_owned());
            }
            match (value, from) {
                (Some(value), None) => {
                    if value.expose().is_empty() || value.expose().len() > MAX_VALUE_BYTES {
                        return refuse(format!("a value must be 1 to {MAX_VALUE_BYTES} bytes"));
                    }
                }
                (None, Some(from)) => {
                    if !is_valid_name(&from.name) {
                        return refuse("from must name a saved secret".to_owned());
                    }
                    if *open {
                        return refuse("a saved secret can't be open text".to_owned());
                    }
                    // Without it, whatever the reader runs would get it.
                    if bound_to.is_none() {
                        return refuse("a saved secret needs a for".to_owned());
                    }
                }
                _ => return refuse("a field needs either value or from".to_owned()),
            }
            if bound_to
                .as_ref()
                .is_some_and(|bound_to| bound_to.size() > MAX_BOUND_TO_BYTES)
            {
                return refuse(format!(
                    "a field's for must be at most {MAX_BOUND_TO_BYTES} bytes of JSON"
                ));
            }
        }
        Ok(())
    }
}

pub(crate) fn validate_request_id(request_id: &str) -> Result<(), SecretsError> {
    let fits = (16..=128).contains(&request_id.len())
        && request_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    if !fits {
        return Err(SecretsError::invalid_request(
            "request_id must match ^[A-Za-z0-9_-]{16,128}$",
        ));
    }
    Ok(())
}

fn is_field_name(name: &str) -> bool {
    name.len() <= 32
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Whether `name` has the form of a one-use value's: `once.<32 hex>`.
pub fn is_once_id(name: &str) -> bool {
    name.strip_prefix(ONCE_PREFIX).is_some_and(|id| {
        id.len() == 32
            && id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use serde_json::json;

    /// A request for one value, with the fields of `change` in place of its own.
    pub fn request(change: Value) -> OnceSetRequest {
        let mut request = json!({
            "request_id": "request-0000000001",
            "reader": "ide",
            "fields": [{"name": "token", "value": "made-up-value"}],
        });
        for (field, value) in change.as_object().unwrap() {
            request[field] = value.clone();
        }
        serde_json::from_value(request).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::request;
    use super::*;
    use crate::error::codes;
    use serde_json::json;

    #[test]
    fn a_request_is_checked_whole_and_never_quoted() {
        let fields = |count: usize| {
            (0..count)
                .map(|n| json!({"name": format!("f{n}"), "value": "v"}))
                .collect::<Vec<_>>()
        };
        for fine in [
            json!({}),
            json!({"request_id": "a".repeat(16)}),
            json!({"request_id": "_-Z9".repeat(32)}),
            json!({"expires_in_s": 1}),
            json!({"expires_in_s": 86_400}),
            json!({"fields": [
                {"name": "a", "value": "v", "for": "x".repeat(MAX_BOUND_TO_BYTES - 2)},
                {"name": "b", "value": "v", "for": "x".repeat(MAX_BOUND_TO_BYTES - 2)}
            ]}),
            json!({"fields": fields(8)}),
            json!({"fields": [{"name": "a".repeat(32), "value": " "}]}),
            json!({"fields": [{"name": "_A1", "value": "v"}]}),
            json!({"fields": [{"name": "a", "value": "x".repeat(MAX_VALUE_BYTES)}]}),
            json!({"fields": [{"name": "a", "from": {"name": "ACME_TOKEN"}, "for": 1}]}),
            json!({"fields": [
                {"name": "a", "from": {"name": "ACME_TOKEN", "store": "env"}, "for": 1}
            ]}),
        ] {
            request(fine).validate().unwrap();
        }
        for wrong in [
            json!({"request_id": "made-up-marker"}),
            json!({"request_id": "a".repeat(129)}),
            json!({"request_id": "made-up-marker/0000"}),
            json!({"reader": ""}),
            json!({"reader": "made-up marker"}),
            json!({"fields": [
                {"name": "a", "value": "v"},
                {"name": "b", "value": "v", "for": "made-up-marker".repeat(MAX_BOUND_TO_BYTES / 14 + 1)}
            ]}),
            json!({"expires_in_s": 0}),
            json!({"expires_in_s": 86_401}),
            json!({"fields": []}),
            json!({"fields": fields(9)}),
            json!({"fields": [{"name": "made-up-marker", "value": "v"}]}),
            json!({"fields": [{"name": "1a", "value": "v"}]}),
            json!({"fields": [{"name": "", "value": "v"}]}),
            json!({"fields": [{"name": "a".repeat(33), "value": "v"}]}),
            json!({"fields": [{"name": "a", "value": "made-up-marker"}, {"name": "a", "value": "v"}]}),
            json!({"fields": [{"name": "a", "value": ""}]}),
            json!({"fields": [{"name": "a", "value": "x".repeat(MAX_VALUE_BYTES + 1)}]}),
            json!({"fields": [{"name": "a"}]}),
            json!({"fields": [{"name": "a", "value": "made-up-marker", "from": {"name": "A"}}]}),
            json!({"fields": [{"name": "a", "from": {"name": "made-up marker"}, "for": 1}]}),
            json!({"fields": [{"name": "a", "from": {"name": "A"}, "for": 1, "open": true}]}),
            json!({"fields": [{"name": "a", "from": {"name": "A"}}]}),
            json!({"fields": [{"name": "a", "from": {"name": "A"}, "for": null}]}),
        ] {
            let shown = wrong.to_string();
            let error = request(wrong).validate().expect_err(&shown);
            assert_eq!(error.code, codes::INVALID_REQUEST);
            assert!(!error.message.contains("made-up"), "{error}");
        }
    }
}
