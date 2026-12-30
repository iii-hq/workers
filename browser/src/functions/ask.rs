//! `browser::ask::get` / `answer` / `file`: what a page asks of whoever
//! watches its tab (`crate::field::ask`).
//!
//! The SDK keeps what a call is given in the engine's traces, but for what has
//! `secret` in its name. The live view of the app says `secret_answer` and
//! `secret_file`: a prompt may ask for a password, and files are the person's.

use schemars::JsonSchema;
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
    #[serde(alias = "secret_answer", deserialize_with = "answer")]
    #[schemars(with = "Answer")]
    pub answer: Answer,
}

/// `{ "ok": false }` closes any question with nothing chosen.
#[derive(Default, Deserialize, JsonSchema)]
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
fn answer<'de, D: Deserializer<'de>>(from: D) -> Result<Answer, D::Error> {
    let form = "answer: an object with `ok` (or `holding`), and `value`, `picked` or `again`";
    let answer = Value::deserialize(from)?;
    if !answer.is_object() {
        return Err(serde::de::Error::custom(form));
    }
    serde_json::from_value(answer).map_err(|_| serde::de::Error::custom(form))
}

impl Answer {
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
            (AskKind::Date | AskKind::Color, None, _) => Err("`value` is missing".to_string()),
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

#[derive(Debug, Serialize, JsonSchema)]
pub struct AskAnswerOutput {
    /// False when that question is not open any more: somebody else answered,
    /// or the page is gone.
    pub ok: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AskFileInput {
    pub session_id: String,
    /// The `id` of the question, one of kind `file`.
    pub ask_id: String,
    #[serde(alias = "secret_file")]
    pub file: Piece,
}

/// A piece of a file. The pieces of a file come in order, and one that may not
/// have arrived is sent again as it was.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct Piece {
    /// Which file: 0, 1, 2…
    pub n: u32,
    /// Its name, which the page sees. For a folder, its path from there
    /// (`photos/2026/a.jpg`).
    pub name: String,
    /// Not used today: the browser goes by the end of the name.
    #[serde(default)]
    pub mime: Option<String>,
    /// Of the whole file, in bytes: at most 200 MB.
    pub size: u64,
    /// Where the piece begins. `0` begins the file again.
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

    /// The names that the traces leave out are the same thing.
    #[test]
    fn what_is_a_persons_own_has_a_name_the_traces_leave_out() {
        let piece = json!({ "n": 0, "name": "a.txt", "size": 1, "at": 0, "data": "YQ==" });
        for (answer, file) in [("answer", "file"), ("secret_answer", "secret_file")] {
            let mut input = json!({ "session_id": "b1", "ask_id": "a1" });
            input[answer] = json!({ "ok": true, "value": "hunter2" });
            let input: AskAnswerInput = serde_json::from_value(input).expect(answer);
            assert_eq!(input.answer.value.as_deref(), Some("hunter2"));
            let mut input = json!({ "session_id": "b1", "ask_id": "a1" });
            input[file] = piece.clone();
            let input: AskFileInput = serde_json::from_value(input).expect(file);
            assert_eq!(input.file.data, "YQ==");
        }
        let wrong = json!({ "session_id": "b1", "ask_id": "a1", "secret_answer": "hunter2" });
        let error = serde_json::from_value::<AskAnswerInput>(wrong)
            .err()
            .unwrap();
        assert!(!error.to_string().contains("hunter2"), "{error}");
    }
}
