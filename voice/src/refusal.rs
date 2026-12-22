//! Errors that never repeat what was sent.
//!
//! iii keeps the error of a call with its span, in the engine's trace store.
//! serde repeats the value it refuses, and handlers repeat an id they do not
//! know, so sound or words sent in the wrong field would be kept there. A
//! refusal names the field instead.

use schemars::{JsonSchema, r#gen::SchemaGenerator, schema::Schema};
use serde::de::{Deserialize, DeserializeOwned, Deserializer, Error as _};
use serde_json::Value;

/// Bytes an error may repeat. A model, a language or a voice is shorter; an
/// id, a recording and a sentence worth keeping are not.
const SHORT: usize = 32;
/// Bytes of a long text that find it again: a recording takes megabytes.
const START: usize = 64;

/// A request, and what its errors must not repeat.
pub struct Checked<T> {
    pub request: T,
    pub sent: Sent,
}

/// The long texts of a request.
#[derive(Default)]
pub struct Sent(Vec<Text>);

struct Text {
    field: String,
    start: String,
    len: usize,
}

/// `name`, unless something else was sent as a name.
fn field(name: &str) -> &str {
    if name.len() < SHORT { name } else { "a field" }
}

impl Sent {
    fn note(&mut self, name: &str, value: &Value) {
        match value {
            Value::String(text) => {
                let text = text.trim();
                if text.len() >= SHORT {
                    self.0.push(Text {
                        field: field(name).to_string(),
                        start: text[..text.floor_char_boundary(START)].to_string(),
                        len: text.len(),
                    });
                }
            }
            Value::Array(items) => items.iter().for_each(|item| self.note(name, item)),
            Value::Object(fields) => fields.iter().for_each(|(name, item)| self.note(name, item)),
            _ => {}
        }
    }

    /// `error`, with the name of a field wherever it repeats its text.
    pub fn hide(&self, mut error: String) -> String {
        for text in &self.0 {
            let mut from = 0;
            while let Some(found) = error[from..].find(&text.start) {
                let at = from + found;
                let end = error.floor_char_boundary(at + text.len);
                error.replace_range(at..end, &text.field);
                from = at + text.field.len();
            }
        }
        error
    }
}

/// What serde says of a value it refuses, without the value.
fn refusal(path: &str, error: &str) -> String {
    if error.starts_with("missing field `") {
        return error.to_string();
    }
    let subject = match path {
        "." => "the request".to_string(),
        path => format!("`{}`", field(path)),
    };
    // The value comes before what was expected, whatever it holds.
    match error.rsplit_once(", expected ") {
        Some((_, expected)) => format!("{subject} is not valid: expected {expected}"),
        None => format!("{subject} is not valid"),
    }
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for Checked<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let mut sent = Sent::default();
        sent.note("the request", &value);
        serde_path_to_error::deserialize(value)
            .map(|request| Self { request, sent })
            .map_err(|refused| {
                let path = refused.path().to_string();
                D::Error::custom(refusal(&path, &refused.into_inner().to_string()))
            })
    }
}

/// The schema of the request itself.
impl<T: JsonSchema> JsonSchema for Checked<T> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::{dictation, speak};
    use serde_json::json;

    const WORDS: &str = "Refund the order of Norte deliveries, please";

    fn refused<T: DeserializeOwned>(request: Value) -> String {
        match serde_json::from_value::<Checked<T>>(request) {
            Ok(_) => panic!("it was taken"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn a_refused_field_is_named_and_not_repeated() {
        let sound = "UklGRiQAAABXQVZF".repeat(200);
        let push = |request| refused::<dictation::PushRequest>(request);
        for (request, error) in [
            (
                json!({ "session_id": "d_1", "seq": sound, "pcm16_base64": "" }),
                "`seq` is not valid: expected u64",
            ),
            (
                json!({ "session_id": "d_1", "seq": 1, "pcm16_base64": [sound] }),
                "`pcm16_base64` is not valid: expected a string",
            ),
            (
                json!({ "session_id": "d_1", "pcm16_base64": sound }),
                "missing field `seq`",
            ),
        ] {
            assert_eq!(push(request), error);
        }
        // The value says it expected something too.
        let words = "call me, expected at nine, expected u64";
        let error = refused::<speak::Request>(json!({ "text": "Hi", "text_format": words }));
        assert!(
            error.starts_with("`text_format` is not valid: expected "),
            "{error}"
        );
        assert!(!error.contains("nine"), "{error}");
        let error = refused::<speak::Request>(json!(sound));
        assert!(error.starts_with("the request is not valid"), "{error}");
        assert!(!error.contains("UklGR"), "{error}");
    }

    #[test]
    fn a_handler_that_repeats_a_long_text_says_its_field() {
        let sound = "UklGRiQAAABXQVZF".repeat(200);
        let sent = |request: Value| {
            let mut sent = Sent::default();
            sent.note("the request", &request);
            sent
        };
        let request = sent(json!({ "session_id": sound, "seq": 1, "hints": ["Ana", WORDS] }));
        assert_eq!(
            request.hide(format!("no session `{sound}`; `{sound}` is not `{WORDS}`")),
            "no session `session_id`; `session_id` is not `hints`"
        );
        // Cut short by whoever wrote the message.
        assert_eq!(
            request.hide(format!("no session `{}…", &sound[..100])),
            "no session `session_id"
        );
        // Sent as the name of a field.
        let named = sent(json!({ (sound.clone()): sound }));
        assert_eq!(named.hide(format!("not `{sound}`")), "not `a field`");
        // Names stay: they say what to mend.
        let error = "unknown model `whisper-huge`".to_string();
        assert_eq!(
            sent(json!({ "id": "whisper-huge" })).hide(error.clone()),
            error
        );
        let accents = "São Tomé e Príncipe, à tarde, às três".repeat(3);
        let error = format!("not `{accents}`");
        assert_eq!(sent(json!({ "text": accents })).hide(error), "not `text`");
    }
}
