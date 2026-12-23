//! Bound work on a dictionary reply. Serde errors can contain the words
//! themselves, so only report counts by reason.
use super::{Dictionary, Entry, FetchError, MAX_ENTRIES, MAX_TERM_BYTES};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Default, PartialEq)]
struct Rejected {
    invalid_word: usize,
    invalid_fields: usize,
    over_limit: usize,
}

impl Rejected {
    fn count(&self) -> usize {
        self.invalid_word + self.invalid_fields + self.over_limit
    }
}

fn decode(rows: &[Value]) -> (Vec<Entry>, Rejected) {
    let mut rejected = Rejected {
        over_limit: rows.len().saturating_sub(MAX_ENTRIES),
        ..Rejected::default()
    };
    let mut entries = Vec::new();
    for row in rows.iter().take(MAX_ENTRIES) {
        match row.get("word").and_then(Value::as_str) {
            Some(word) if word.len() <= MAX_TERM_BYTES && !word.trim().is_empty() => {}
            _ => {
                rejected.invalid_word += 1;
                continue;
            }
        }
        match Entry::deserialize(row) {
            Ok(entry) => entries.push(entry),
            Err(_) => rejected.invalid_fields += 1,
        }
    }
    (entries, rejected)
}

impl Dictionary {
    /// Keep usable rows of a partial reply. Only an explicit empty list
    /// or a list without active entries intentionally clears the vocabulary.
    pub fn from_reply(reply: &Value) -> Result<Self, FetchError> {
        let rows =
            reply
                .get("entries")
                .unwrap_or(reply)
                .as_array()
                .ok_or(FetchError::Malformed(
                    "dictionary::list expected an array or {entries: [...]}",
                ))?;
        let (entries, rejected) = decode(rows);
        if rejected.count() > 0 {
            tracing::warn!(
                rejected = rejected.count(),
                invalid_word = rejected.invalid_word,
                invalid_fields = rejected.invalid_fields,
                over_limit = rejected.over_limit,
                "dictionary::list rejected entries"
            );
            if entries.is_empty() {
                return Err(FetchError::Malformed(
                    "dictionary::list had no valid entries",
                ));
            }
        }
        Ok(Self::new(entries))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn malformed_is_distinct_from_empty() {
        for reply in [
            Value::Null,
            json!({"unexpected": true}),
            json!({"entries": "private"}),
        ] {
            let Err(FetchError::Malformed(reason)) = Dictionary::from_reply(&reply) else {
                panic!("malformed list accepted");
            };
            assert_eq!(
                reason,
                "dictionary::list expected an array or {entries: [...]}"
            );
        }
        assert!(Dictionary::from_reply(&json!([{"word": 7}])).is_err());
        for reply in [
            json!([]),
            json!({"entries": []}),
            json!([{"word":"a","status":"pending"}]),
        ] {
            assert!(Dictionary::from_reply(&reply).unwrap().is_empty());
        }
    }

    #[test]
    fn partial_lists_count_rejections_and_keep_valid_words() {
        let mut rows = vec![
            json!({"word": "ok"}),
            json!({"nope": 1}),
            json!({"word":"  "}),
            json!({"word":"x".repeat(MAX_TERM_BYTES + 1)}),
            json!(["positional"]),
            json!({"word":"private", "replaces": 42}),
        ];
        let partial = Dictionary::from_reply(&Value::Array(rows.clone())).unwrap();
        assert_eq!(partial.hints(None).as_deref(), Some("ok"));
        rows.resize(MAX_ENTRIES + 2, json!({"word":"valid"}));
        assert_eq!(
            decode(&rows).1,
            Rejected {
                invalid_word: 4,
                invalid_fields: 1,
                over_limit: 2
            }
        );
    }
}
