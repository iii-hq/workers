//! What a caller sends, read as a function's request. serde quotes a value
//! that does not fit in its error, and an error is kept in the engine's
//! traces: with a memory's words where a list belongs, it would keep them
//! there. Here an error names the field and what fits in it, never the value.

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use schemars::r#gen::SchemaGenerator;
use schemars::schema::Schema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// A handler's input that is a `T`, or says why it is not one. For the SDK it
/// always fits, so the SDK never writes the error; its schema is `T`'s.
pub struct Fits<T>(Result<T, String>);

impl<T> Fits<T> {
    /// The request, or the SDK's own error for one that does not fit.
    pub fn get(self) -> Result<T, Error> {
        self.0.map_err(Error::Serde)
    }
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for Fits<T> {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        Value::deserialize(input).map(|value| Self(read(value)))
    }
}

impl<T: JsonSchema> JsonSchema for Fits<T> {
    fn is_referenceable() -> bool {
        T::is_referenceable()
    }
    fn schema_name() -> String {
        T::schema_name()
    }
    fn schema_id() -> std::borrow::Cow<'static, str> {
        T::schema_id()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        T::json_schema(generator)
    }
}

/// `value` as a `T`.
pub fn read<T: DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_path_to_error::deserialize(value).map_err(|e| {
        let why = unfit(e.inner());
        match e.path().to_string().as_str() {
            "." => why,
            field => format!("`{field}`: {why}"),
        }
    })
}

/// An error of serde's, without the value.
pub fn unfit(error: &serde_json::Error) -> String {
    without_the_value(&error.to_string())
}

/// serde writes `<what it is> <the value>, expected <what fits>`, the value in
/// quotes. What is not written so and is not known to hold none is not told.
fn without_the_value(error: &str) -> String {
    if let Some((got, fits)) = error.rsplit_once(", expected ") {
        let what = got.split(['"', '`']).next().unwrap_or_default().trim_end();
        return format!("{what}, expected {fits}");
    }
    if error.starts_with("missing field `") {
        return error.to_string();
    }
    "it does not fit this function's input".into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[derive(Debug, Deserialize)]
    #[allow(dead_code)]
    struct Ask {
        text: String,
        #[serde(default)]
        tags: Vec<String>,
        #[serde(default)]
        how: How,
        #[serde(default)]
        any: Option<Any>,
    }
    #[derive(Debug, Default, Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum How {
        #[default]
        Words,
        Meaning,
    }
    #[derive(Debug, Deserialize)]
    #[serde(untagged)]
    #[allow(dead_code)]
    enum Any {
        Number(u64),
        Flag(bool),
    }

    #[test]
    fn an_error_names_the_field_and_what_fits_and_never_the_value() {
        let why = |value| read::<Ask>(value).unwrap_err();
        let said = "Ana said \"nuts\", expected `never`";
        for (ask, says) in [
            (
                json!({ "text": "x", "tags": said }),
                "`tags`: invalid type: string, expected a sequence",
            ),
            (
                json!({ "text": "x", "tags": ["a", { "of": said }] }),
                "`tags[1]`: invalid type: map, expected a string",
            ),
            (
                json!({ "text": 471 }),
                "`text`: invalid type: integer, expected a string",
            ),
            (
                json!({ "text": "x", "how": said }),
                "`how`: unknown variant, expected `words` or `meaning`",
            ),
            (
                json!({ "text": "x", "any": said }),
                "`any`: it does not fit this function's input",
            ),
            (json!({ "tags": [] }), "missing field `text`"),
        ] {
            assert_eq!(why(ask), says);
        }
        assert_eq!(
            why(json!(said)),
            "invalid type: string, expected struct Ask"
        );
    }
}
