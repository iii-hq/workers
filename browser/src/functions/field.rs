//! `browser::field::get` / `edit` / `step`: the field of a tab that has the
//! focus, for the keyboard of whoever watches it (`crate::field`). Plumbing of
//! the live view, not agent surface: an agent fills a form with
//! `browser::act`.

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// Edits of one call, and the characters they bring.
const MAX_EDITS: usize = 1_000;
const MAX_TEXT: usize = 200_000;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FieldGetInput {
    pub session_id: String,
    /// Who asks (up to 128 characters), as in `browser::stream::start`.
    #[serde(default)]
    pub viewer_id: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct FieldEditInput {
    pub session_id: String,
    /// Whose edits they are: their numbers count for each viewer.
    pub viewer_id: String,
    /// The `id` of the field they were made in. When another has the focus
    /// they are refused: none lands in another field.
    pub field: String,
    /// In the order they were made (at most 1000). Named so because the
    /// engine's traces keep no value with `secret` in its name, and a person
    /// writes passwords too.
    #[serde(deserialize_with = "edits")]
    #[schemars(with = "Vec<Edit>")]
    pub secret_edits: Vec<Edit>,
}

/// One thing the keyboard did: a stretch replaced (`from`, `to`, `text`), the
/// caret moved (`select`), a `key`, or a `step` to another field.
#[derive(Clone, Default, Deserialize, JsonSchema)]
pub struct Edit {
    /// 1, 2, 3… for one viewer, over the video too. One not above the last
    /// that was taken is ignored, so an edit can be sent again.
    #[serde(default)]
    pub n: Option<u64>,
    /// The `rev` of the state the viewer's text began from. Edits in a row
    /// carry the same one, and each one's places are in what those before it
    /// made of that text.
    #[serde(default)]
    pub rev: Option<u64>,
    /// Places in UTF-16 units.
    #[serde(default)]
    pub from: Option<u32>,
    #[serde(default)]
    pub to: Option<u32>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub select: Option<[u32; 2]>,
    /// `Enter`, `Tab` or `Escape`.
    #[serde(default)]
    pub key: Option<String>,
    /// `1` goes to the next field, `-1` to the previous one, once the edits
    /// before it are done. Those after it are for the field that was left.
    #[serde(default)]
    pub step: Option<i32>,
}

impl Edit {
    /// Letters and the caret are the page's script's to do, several at once.
    pub fn is_text(&self) -> bool {
        self.key.is_none() && self.step.is_none()
    }
}

/// What a `step` may be, for whoever sent another.
pub const STEPS: &str = "`step` is 1 (next), -1 (previous) or 0 (leaves the field)";

pub fn is_step(step: i32) -> bool {
    (-1..=1).contains(&step)
}

/// What is written stays out of the error, which goes in logs.
fn edits<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<Edit>, D::Error> {
    let refused = |why: &str| serde::de::Error::custom(format!("edits: {why}"));
    let edits: Vec<Edit> = Value::deserialize(from)
        .and_then(|edits| serde_json::from_value(edits).map_err(serde::de::Error::custom))
        .map_err(|_: D::Error| {
            refused(
                "a list of { n, rev, from, to, text }, { n, rev, select: [from, to] }, \
                 { n, key } or { n, step }",
            )
        })?;
    if edits.len() > MAX_EDITS {
        return Err(refused("at most 1000 in a call"));
    }
    if edits
        .iter()
        .any(|edit| edit.step.is_some_and(|step| !is_step(step)))
    {
        return Err(refused(STEPS));
    }
    let text = |edit: &Edit| edit.text.as_ref().map_or(0, String::len);
    if edits.iter().map(text).sum::<usize>() > MAX_TEXT {
        return Err(refused("at most 200000 bytes of text in a call"));
    }
    Ok(edits)
}

/// Edits that came over the video, in the same form. Nobody is there to hear an
/// error: those that are none, or too many, come back with their numbers alone,
/// for the field to refuse, or they would be sent again for good.
pub fn edits_of(edits: Value) -> Result<Vec<Edit>, Vec<Edit>> {
    let number = |edit: &Value| edit["n"].as_u64();
    let numbers = edits.as_array().into_iter().flatten().filter_map(number);
    let numbers = numbers.map(|n| Edit {
        n: Some(n),
        ..Edit::default()
    });
    let numbers = numbers.collect();
    self::edits(edits).map_err(|_: serde_json::Error| numbers)
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FieldStepInput {
    pub session_id: String,
    #[serde(default)]
    pub viewer_id: Option<String>,
    /// The `id` of the field the viewer is in. When another has the focus by
    /// now, nothing moves.
    #[serde(default)]
    pub field: Option<String>,
    /// `1` moves to the next field, `-1` to the previous one, `0` leaves it.
    pub step: i32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn input(edits: Value) -> Result<FieldEditInput, serde_json::Error> {
        serde_json::from_value(
            json!({ "session_id": "b1", "viewer_id": "v", "field": "f1-1", "secret_edits": edits }),
        )
    }

    #[test]
    fn an_edit_that_is_none_is_refused_without_what_is_written() {
        for wrong in [
            json!([{ "n": 1, "from": "opensesame", "to": 0, "text": "x" }]),
            json!([{ "n": 1, "from": 0, "to": 0, "text": ["opensesame"] }]),
            json!("opensesame"),
            json!([{ "n": 1, "select": "opensesame" }]),
            json!([{ "n": 1, "text": "opensesame".repeat(20_001) }]),
            json!([{ "n": 1, "text": "opensesame" }, { "n": 2, "step": 5 }]),
        ] {
            let error = input(wrong).err().expect("refused").to_string();
            assert!(error.starts_with("edits: "), "{error}");
            assert!(!error.contains("opensesame"), "{error}");
        }
    }

    /// A trace would keep it under any other name.
    #[test]
    fn what_is_written_has_one_name() {
        let edits = json!([{ "n": 1, "text": "opensesame" }]);
        let other =
            json!({ "session_id": "b1", "viewer_id": "v", "field": "f1-1", "edits": edits });
        let error = serde_json::from_value::<FieldEditInput>(other).err();
        let error = error.expect("refused").to_string();
        assert!(error.contains("`secret_edits`"), "{error}");
        assert!(!error.contains("opensesame"), "{error}");
    }

    #[test]
    fn edits_over_the_video_that_are_none_keep_their_numbers() {
        let long = "a".repeat(MAX_TEXT);
        let edits = json!([{ "n": 7, "text": "b" }, { "n": 8, "text": long }, { "text": "c" }]);
        let refused = edits_of(edits).err().expect("too long");
        let numbers: Vec<_> = refused.iter().map(|edit| edit.n).collect();
        assert_eq!(numbers, [Some(7), Some(8)]);
        assert!(refused.iter().all(|edit| edit.text.is_none()));
        assert!(edits_of(json!("no")).is_err_and(|edits| edits.is_empty()));
        assert!(edits_of(json!([{ "n": 9, "text": "d" }])).is_ok_and(|edits| edits.len() == 1));
    }

    #[test]
    fn what_an_edit_brings_more_is_ignored() {
        let more = json!([{ "n": 3, "rev": 4, "select": [1, 2], "composing": true, "new": {} }]);
        let edits = input(more).unwrap().secret_edits;
        assert_eq!(edits.len(), 1);
        assert_eq!(
            (edits[0].n, edits[0].rev, edits[0].select),
            (Some(3), Some(4), Some([1, 2]))
        );
    }
}
