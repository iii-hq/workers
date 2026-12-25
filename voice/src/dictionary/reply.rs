//! Bound work on a dictionary reply. Serde errors can contain the words
//! themselves, so only report counts by reason.
use super::{Dictionary, Entry, FetchError, MAX_ENTRIES, MAX_TERM_BYTES};
use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Rejected {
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

/// Preserve the counts on failure too. A wholly invalid list must not
/// clear a previous list, while an explicitly empty one should.
pub(super) fn parse(reply: &Value) -> (Result<Dictionary, FetchError>, Rejected) {
    let Some(rows) = reply.get("entries").unwrap_or(reply).as_array() else {
        return (
            Err(FetchError::Malformed(
                "dictionary::list expected an array or {entries: [...]}",
            )),
            Rejected::default(),
        );
    };
    let (entries, rejected) = decode(rows);
    if entries.is_empty() && !rows.is_empty() {
        return (
            Err(FetchError::Malformed(
                "dictionary::list had no valid entries",
            )),
            rejected,
        );
    }
    (Ok(Dictionary::new(entries)), rejected)
}

impl Dictionary {
    pub fn from_reply(reply: &Value) -> Result<Self, FetchError> {
        parse(reply).0
    }
}

/// Log changes in outcome or rejection counts, never the raw reply.
#[derive(Default)]
pub(super) struct Warnings {
    /// The configured worker, by its name.
    worker: String,
    last: Option<(&'static str, &'static str, Rejected)>,
}

impl Warnings {
    pub(super) fn of(worker: &str) -> Self {
        Self {
            worker: worker.to_string(),
            last: None,
        }
    }

    pub(super) fn update(
        &mut self,
        error: Option<&FetchError>,
        rejected: Rejected,
        answered: bool,
    ) -> bool {
        let retained = if answered {
            "keeping the last list"
        } else {
            "no vocabulary available"
        };
        let (reason, action) = match error {
            Some(FetchError::Missing(reason)) => (*reason, "no vocabulary until then"),
            Some(FetchError::Malformed(reason)) => (*reason, retained),
            Some(FetchError::Failed) => ("dictionary call failed", retained),
            None if rejected.count() > 0 => {
                ("dictionary::list rejected entries", "using valid rows")
            }
            _ => {
                self.last = None;
                return false;
            }
        };
        let warning = (reason, action, rejected);
        if self.last.replace(warning) == Some(warning) {
            return false;
        }
        tracing::warn!(
            worker = %self.worker,
            rejected = rejected.count(),
            invalid_word = rejected.invalid_word,
            invalid_fields = rejected.invalid_fields,
            over_limit = rejected.over_limit,
            "{reason}; {action}"
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn warnings_follow_changes_in_counts_and_ownership() {
        let mut warnings = Warnings::default();
        let none = Rejected::default();
        let (bad, counts) = parse(&json!([{"word":42}]));
        let malformed = bad.as_ref().err();
        assert!(warnings.update(Some(&FetchError::Failed), none, false));
        assert!(!warnings.update(Some(&FetchError::Failed), none, false));
        assert!(warnings.update(Some(&FetchError::Failed), none, true));
        assert!(!warnings.update(Some(&FetchError::Failed), none, true));
        assert!(warnings.update(malformed, counts, false));
        assert_eq!(warnings.last.unwrap().1, "no vocabulary available");
        assert!(!warnings.update(malformed, counts, false));
        assert!(warnings.update(malformed, counts, true));
        assert_eq!(warnings.last.unwrap().1, "keeping the last list");
        assert!(!warnings.update(malformed, counts, true));
        assert!(warnings.update(Some(&FetchError::Missing("gone")), none, true));
        assert!(!warnings.update(Some(&FetchError::Missing("gone")), none, true));
        assert!(warnings.update(None, counts, true));
        assert!(!warnings.update(None, counts, true));
        let more = Rejected {
            invalid_word: 2,
            ..none
        };
        assert!(warnings.update(None, more, true));
        assert!(!warnings.update(None, none, true));
        assert!(warnings.update(None, more, true));
    }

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
