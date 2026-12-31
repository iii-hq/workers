//! `browser::ask::get` / `answer` / `file`: what a page asks of whoever
//! watches its tab (`crate::field::ask`).
//!
//! The SDK keeps what a call is given in the engine's traces, but for what has
//! `secret` in its name, as an answer and a file have here: a prompt may ask
//! for a password, and files are the person's.

use schemars::JsonSchema;
use serde::de::{DeserializeOwned, Error};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::field::ask::AskKind;

/// Decoded bytes of a piece of a file, and of a file.
pub const MAX_PIECE: usize = 512 * 1024;
pub const MAX_FILE: u64 = 200 * 1024 * 1024;
/// Characters written in an answer, and options picked.
const MAX_VALUE: usize = 20_000;
const MAX_PICKED: usize = 10_000;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AskGetInput {
    pub session_id: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct AskAnswerInput {
    pub session_id: String,
    /// The `id` of the question.
    pub ask_id: String,
    #[serde(deserialize_with = "answer")]
    #[schemars(with = "Answer")]
    pub secret_answer: Answer,
}

/// `{ "ok": false }` closes any question with nothing chosen.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    #[serde(default)]
    pub ok: Option<bool>,
    /// `prompt`: the text. `date`: as HTML writes a value of its type
    /// (`2026-12-29`), `""` clears it. `color`: `#1e90ff`.
    #[serde(default)]
    pub value: Option<String>,
    /// `list`: the `i` of each option chosen, all of them.
    #[serde(default)]
    pub picked: Option<Vec<u32>>,
    /// `alert`, `confirm`, `prompt`: `false` answers this page's next ones
    /// without asking, until the tab goes to another page.
    #[serde(default)]
    pub again: Option<bool>,
    /// `file`: `true` answers nothing and keeps the question open for ten
    /// minutes from now, while the person chooses.
    #[serde(default)]
    pub holding: Option<bool>,
}

/// What a person answered stays out of the error, which goes in logs.
fn own<'de, T: DeserializeOwned, D: Deserializer<'de>>(from: D, form: &str) -> Result<T, D::Error> {
    let value = Value::deserialize(from)?;
    if !value.is_object() {
        return Err(Error::custom(form));
    }
    serde_json::from_value(value).map_err(|_| Error::custom(form))
}

fn answer<'de, D: Deserializer<'de>>(from: D) -> Result<Answer, D::Error> {
    let form =
        "secret_answer: an object with `ok` (or `holding`), and `value`, `picked` or `again`";
    own(from, form)
}

fn piece<'de, D: Deserializer<'de>>(from: D) -> Result<Piece, D::Error> {
    let form = "secret_file: an object with `n`, `name`, `size`, `at` and `data`";
    own(from, form)
}

impl Answer {
    /// The worker's own.
    pub fn with(ok: bool) -> Self {
        Self {
            ok: Some(ok),
            ..Self::default()
        }
    }

    /// Whether it says what a question of this kind takes.
    pub fn fits(&self, kind: AskKind, several: bool) -> Result<(), String> {
        let Some(ok) = self.ok else {
            return Err("an answer says `ok`".to_string());
        };
        let long = |value: &String| value.chars().count() > MAX_VALUE;
        if self.value.as_ref().is_some_and(long) {
            return Err(format!("at most {MAX_VALUE} characters"));
        }
        if !ok {
            return Ok(());
        }
        match (kind, &self.value, &self.picked) {
            (AskKind::Prompt | AskKind::Date | AskKind::Color, None, _) => {
                Err("`value` is missing".to_string())
            }
            (AskKind::List, _, None) => Err("`picked` is missing".to_string()),
            (AskKind::List, _, Some(picked)) if !several && picked.len() != 1 => {
                Err("this list takes one option".to_string())
            }
            (AskKind::List, _, Some(picked)) if picked.len() > MAX_PICKED => {
                Err(format!("at most {MAX_PICKED} options"))
            }
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct AskAnswerOutput {
    /// False when that question is not open any more: somebody else answered,
    /// or the page is gone.
    pub ok: bool,
}

#[derive(Deserialize, JsonSchema)]
pub struct AskFileInput {
    pub session_id: String,
    /// The `id` of the question, one of kind `file`.
    pub ask_id: String,
    #[serde(deserialize_with = "piece")]
    #[schemars(with = "Piece")]
    pub secret_file: Piece,
}

/// A piece of a file. The pieces of a file come in order, and one that may not
/// have arrived is sent again as it was.
#[derive(Deserialize, JsonSchema)]
pub struct Piece {
    /// Which file: 0, 1, 2…, in order.
    pub n: u32,
    /// Its name, which the page sees. For a folder, its path from there
    /// (`photos/2026/a.jpg`).
    pub name: String,
    /// Not used today: the browser goes by the end of the name.
    #[serde(default)]
    pub mime: Option<String>,
    /// Of the whole file, in bytes: at most 200 MB.
    pub size: u64,
    /// Where the piece begins. `0` begins the file again, and that of file 0
    /// the whole choice: those that came before are dropped.
    pub at: u64,
    /// At most 512 KiB, base64.
    pub data: String,
}

impl Piece {
    pub fn fits(&self, bytes: usize) -> Result<(), String> {
        let end = self.at.checked_add(bytes as u64);
        if self.size > MAX_FILE {
            Err("a file has at most 200 MB".to_string())
        } else if bytes > MAX_PIECE {
            Err("a piece has at most 512 KiB".to_string())
        } else if end.is_none_or(|end| end > self.size) {
            Err("the piece goes past the file's size".to_string())
        } else if bytes == 0 && self.size > 0 {
            Err("the piece is empty".to_string())
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The traces leave out what has such a name, and the errors go in logs.
    #[test]
    fn what_a_person_gives_is_in_no_error() {
        let with = |name: &str, value: Value| {
            let mut input = json!({ "session_id": "b1", "ask_id": "a1" });
            input[name] = value;
            input
        };
        let answer = |name, value| serde_json::from_value::<AskAnswerInput>(with(name, value));
        let file = |name, value| serde_json::from_value::<AskFileInput>(with(name, value));
        let said = json!({ "ok": true, "value": "hunter2" });
        let given = answer("secret_answer", said.clone()).ok().unwrap();
        assert_eq!(given.secret_answer.value.as_deref(), Some("hunter2"));
        let piece = json!({ "n": 0, "name": "a.txt", "size": 1, "at": 0, "data": "YQ==" });
        let given = file("secret_file", piece.clone()).ok().unwrap();
        assert_eq!(given.secret_file.data, "YQ==");

        let misspelt = json!({ "ok": true, "vaule": "hunter2" });
        for wrong in [
            json!("hunter2"),
            json!({ "ok": "hunter2" }),
            json!([1]),
            misspelt,
        ] {
            let error = answer("secret_answer", wrong).err().unwrap().to_string();
            assert!(
                error.contains("`ok`") && !error.contains("hunter2"),
                "{error}"
            );
        }
        for wrong in [json!("hunter2"), json!({ "n": "hunter2" })] {
            let error = file("secret_file", wrong).err().unwrap().to_string();
            assert!(
                error.contains("`data`") && !error.contains("hunter2"),
                "{error}"
            );
        }
        // No other name for them.
        let error = answer("answer", said).err().unwrap().to_string();
        assert!(error.contains("`secret_answer`"), "{error}");
        let error = file("file", piece).err().unwrap().to_string();
        assert!(error.contains("`secret_file`"), "{error}");
    }
}
