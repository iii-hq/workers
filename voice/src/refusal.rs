//! Errors that never repeat what was sent.
//!
//! iii keeps the error of a call with its span, in the engine's trace store.
//! serde repeats the value it refuses, a service or a command may repeat its
//! input, and sound or words sent in the wrong field would be kept there too.
//! So an error names the field, whoever writes it: a handler never quotes what
//! it got, however short.

use schemars::{JsonSchema, r#gen::SchemaGenerator, schema::Schema};
use serde::de::{Deserialize, DeserializeOwned, Deserializer, Error as _};
use serde_json::Value;

/// Bytes a text needs to be looked for in every error, in case a handler
/// quotes it all the same: a shorter one is part of other words.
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

/// Ids of services: one list, or one for each side.
const YESES: [&str; 2] = ["agreed", "agreed_for"];

/// Whether an item of [`YESES`] can be the id of a service, `address:<host>`
/// at the longest. Those are in the refusals on purpose: an app keeps the yes
/// under the id it reads there.
fn is_an_id(item: &Value) -> bool {
    let id = item.as_str().unwrap_or_default();
    id.len() <= 261 && !id.contains(char::is_whitespace)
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
            Value::Array(items) => items
                .iter()
                .filter(|item| !YESES.contains(&name) || !is_an_id(item))
                .for_each(|item| self.note(name, item)),
            Value::Object(fields) => fields.iter().for_each(|(inner, item)| {
                let yeses = YESES.contains(&name);
                self.note(if yeses { name } else { inner }, item)
            }),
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

/// What a speech service says of a request it refuses. Its message may repeat
/// the text to read or a transcription prompt. These three name what to mend, and
/// without them it is one of the `settings`.
pub fn service_error(
    url: &str,
    status: reqwest::StatusCode,
    body: &[u8],
    text: &str,
    settings: &str,
) -> String {
    /// What this worker names in its requests.
    const FIELDS: [&str; 7] = [
        "file",
        "input",
        "language",
        "model",
        "prompt",
        "response_format",
        "voice",
    ];
    let body: Value = serde_json::from_slice(body).unwrap_or_default();
    let names: Vec<&str> = ["type", "code", "param"]
        .iter()
        .filter_map(|key| body["error"][*key].as_str())
        .filter(|name| {
            // An arbitrary provider code can repeat a normalized word from
            // the text or prompt. Keep only known diagnostic names.
            let code = matches!(
                *name,
                "invalid_request_error"
                    | "content_policy"
                    | "content_policy_violation"
                    | "invalid_api_key"
                    | "insufficient_quota"
                    | "rate_limit_exceeded"
                    | "model_not_found"
                    | "unsupported_value"
                    | "unsupported_parameter"
            );
            FIELDS.contains(name) || (code && !text.contains(*name))
        })
        .collect();
    let (names, check) = match names.as_slice() {
        [] => (String::new(), format!("; check {settings}")),
        names => (format!(" ({})", names.join(", ")), String::new()),
    };
    format!(
        "{url} answered {status}{names}; its message may repeat the request, so it is not here{check}"
    )
}

/// The start of what a command printed, unless a part of something it was
/// `given` is anywhere in it: then the `setting` it ran with, and where to see
/// the rest. All of `output`: cut before, it could end in a part too short to
/// find.
pub fn printed(output: &[u8], given: &[&str], program: &str, setting: &str) -> String {
    /// Characters of it that are worth keeping.
    const KEPT: usize = 600;
    let output = String::from_utf8_lossy(output);
    if given.iter().any(|given| repeats(&output, given)) {
        return format!(
            "what it printed may repeat its input, so it is neither here nor in the worker's log. \
             Check {setting}; to see it, run `{program}` by hand on the worker's computer"
        );
    }
    output.trim().chars().take(KEPT).collect()
}

/// Whether a part of `given` is in `output`, by letters alone.
fn repeats(output: &str, given: &str) -> bool {
    /// Letters in a row that both have by more than chance.
    const RUN: usize = 12;
    /// Letters of a word that says something by itself.
    const LEAST: usize = 4;
    let letters = |text: &str| -> Vec<char> {
        let letters = text.chars().filter(|c| c.is_alphanumeric());
        letters.flat_map(char::to_lowercase).collect()
    };
    let words = |text: &str| -> Vec<Vec<char>> {
        let words = text.split(|c: char| !c.is_alphanumeric()).map(letters);
        words.filter(|word| !word.is_empty()).collect()
    };
    let sent = letters(given);
    if sent.is_empty() {
        return false;
    }
    let (said, given) = (words(output), words(given));
    if sent.len() < LEAST {
        return said.windows(given.len()).any(|part| part == given);
    }
    let long = given.iter().filter(|word| word.len() >= LEAST);
    if long.into_iter().any(|word| said.contains(word)) {
        return true;
    }
    let run = sent.len().min(RUN);
    let parts: std::collections::HashSet<&[char]> = sent.windows(run).collect();
    letters(output)
        .windows(run)
        .any(|part| parts.contains(part))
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
    fn a_service_that_repeats_the_text_leaves_only_names() {
        let refused = |body: Value| {
            let status = reqwest::StatusCode::BAD_REQUEST;
            let settings = "tts.openai.model (`tts-1`)";
            service_error(
                "https://s/v1",
                status,
                body.to_string().as_bytes(),
                WORDS,
                settings,
            )
        };
        let error = refused(json!({ "error": {
            "message": format!("cannot read: {WORDS}"), "type": "invalid_request_error",
            "param": "input", "code": WORDS,
        } }));
        assert!(
            error.starts_with(
                "https://s/v1 answered 400 Bad Request (invalid_request_error, input);"
            ),
            "{error}"
        );
        assert!(!error.contains("Norte"), "{error}");
        assert!(!error.contains("check"), "{error}");
        // One word of it is as good as a code, and says no less.
        let one = json!({ "error": { "type": "Norte", "code": "Refund", "param": "voice" } });
        let error = refused(one);
        assert!(error.contains(" 400 Bad Request (voice);"), "{error}");
        for body in [
            json!({ "detail": WORDS }),
            json!(WORDS),
            json!(null),
            json!({ "error": { "code": "Norte" } }),
        ] {
            let error = refused(body);
            assert!(!error.contains("Norte"), "{error}");
            assert!(
                error.ends_with("; check tts.openai.model (`tts-1`)"),
                "{error}"
            );
        }
    }

    #[test]
    fn a_refused_prompt_names_the_field_without_echoing_dictionary_words() {
        let prompt = "internal.project, Private_Name, secret-term";
        let body = json!({"error": {
            "type": "rejected_internal.project", "code": "private_name", "param": "prompt",
            "message": prompt
        }});
        let error = service_error(
            "https://s/v1",
            reqwest::StatusCode::BAD_REQUEST,
            body.to_string().as_bytes(),
            prompt,
            "stt.openai.model",
        );
        assert!(error.contains(" 400 Bad Request (prompt);"), "{error}");
        for term in prompt.to_ascii_lowercase().split(", ") {
            assert!(!error.to_ascii_lowercase().contains(term), "{error}");
        }
    }

    #[test]
    fn a_command_that_repeats_its_input_is_not_quoted() {
        let print = |output: &[u8], given| printed(output, &["", given], "say", "tts.voice");
        let shown = |output: &str, given| print(output.as_bytes(), given) == output;
        let missing = "piper: error while loading shared libraries: libonnxruntime.so.1";
        assert!(shown(missing, WORDS));
        assert!(shown(missing, ""));
        assert!(!shown(&format!("cannot say '{WORDS}'"), WORDS));
        // A part of it, in other clothes.
        assert!(!shown("bad phoneme in: ORDER OF  NORTE,", WORDS));
        assert!(!shown("Voice `Mira' not found.", "Mira"));
        let accents = "São Tomé e Príncipe";
        assert!(!shown("não sei ler \"são tomé e príncipe\"", accents));
        // A single word of it.
        assert!(!shown("unknown word: Norte", WORDS));
        assert!(shown("unknown word: the", WORDS));
        assert!(shown("he reordered it", WORDS));
        // Too short to be looked for in the middle of a word.
        assert!(!shown("cannot say: HIV", "HIV"));
        assert!(shown("no archive here", "HIV"));
        assert!(!shown("cannot say: \"I am\"", "I am."));
        assert!(shown("I cannot, am I wrong", "I am"));
        // Kept to a length once it is known to be clean, not before.
        let long = format!("{}HIVpositive test result", "!".repeat(289));
        assert!(!shown(&long, "HIVpositive test result"));
        assert_eq!(print(&[b'x'; 900], WORDS).len(), 600);
        // What to look at instead.
        let hidden = print(b"Voice `Mira' not found.", "Mira");
        assert!(hidden.contains("Check tts.voice; "), "{hidden}");
        assert!(hidden.contains("run `say` by hand"), "{hidden}");
        assert!(!hidden.contains("Mira"), "{hidden}");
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
        // The id of a service that was agreed to is not a text of the person's.
        let mira = "address:speech-of-mira.example.com";
        let request = sent(json!({ "text": WORDS, "agreed": [mira] }));
        for error in [mira.to_string(), format!("{mira}.internal")] {
            assert_eq!(request.hide(error.clone()), error);
        }
        assert_eq!(request.hide(WORDS.into()), "text");
        let each = json!({ "listening": [mira], "reading": [WORDS] });
        let each = sent(json!({ "agreed_for": each }));
        assert_eq!(each.hide(mira.to_string()), mira);
        assert_eq!(each.hide(WORDS.into()), "agreed_for");
        // The same word in another list may be one of the person's.
        let hints = sent(json!({ "hints": [mira] }));
        assert_eq!(hints.hide(mira.into()), "hints");
        let words = sent(json!({ "agreed": [WORDS] }));
        assert_eq!(words.hide(WORDS.into()), "agreed");
        let accents = "São Tomé e Príncipe, à tarde, às três".repeat(3);
        let error = format!("not `{accents}`");
        assert_eq!(sent(json!({ "text": accents })).hide(error), "not `text`");
    }
}
