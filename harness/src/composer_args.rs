//! The run settings a person picked in the chat composer
//! (`TurnOptions::composer_args`).
//!
//! A kit profile declares a few `options`; the composer stores the picks in
//! session metadata `profile_args`, keyed by profile id. The harness reads the
//! entry for the turn's agent once per seeding send and names it to the model
//! in the runtime context ([`runtime_line`]), which the kits read as an
//! `args:` line that a typed `args:` line overrides. Nothing here merges or
//! interprets the pairs: that stays in the kit, where goal boundaries are.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

/// Session-metadata key holding the picks: `{ "<profile id>": { "<key>": "<value>" } }`.
pub const METADATA_KEY: &str = "profile_args";
/// The contract caps a profile at 8 options; this bounds a hand-written entry.
const MAX_PAIRS: usize = 16;
/// A cleared entry; a real pair always contains `=`.
const NONE: &str = "none";

/// `^[a-z][a-z0-9_]{0,31}$`
fn valid_key(key: &str) -> bool {
    let mut bytes = key.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        && key.len() <= 32
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// `^[A-Za-z0-9_.,:/@+-]{0,64}$`
fn valid_value(value: &str) -> bool {
    value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.,:/@+-".contains(&b))
}

/// The picks stored for `profile_id`, as `k=v` pairs sorted by key and joined
/// by spaces, or `"none"` when the entry holds no valid pair. `None` when the
/// turn has no agent or its entry is absent or not an object.
pub fn from_metadata(metadata: &Map<String, Value>, profile_id: Option<&str>) -> Option<String> {
    let entry = metadata.get(METADATA_KEY)?.get(profile_id?)?.as_object()?;
    let pairs: BTreeMap<&str, &str> = entry
        .iter()
        .filter_map(|(k, v)| Some((k.as_str(), v.as_str()?)))
        .filter(|(k, v)| valid_key(k) && valid_value(v))
        .collect(); // BTreeMap: never trust serde_json::Map order (preserve_order)
    let line = pairs
        .iter()
        .take(MAX_PAIRS)
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(" ");
    Some(if line.is_empty() { NONE.into() } else { line })
}

/// The runtime-context line naming the composer args to the model.
pub fn runtime_line(args: &str) -> String {
    if args == NONE {
        return "Composer args: none (the person cleared their composer settings).".into();
    }
    format!(
        "Composer args: {args} (run settings the person picked in this chat's composer). Read \
         them as an `args:` line on a message of theirs that starts a goal; an arg typed in that \
         message wins. They change no work already running."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn args(metadata: Value, profile: Option<&str>) -> Option<String> {
        from_metadata(metadata.as_object().unwrap(), profile)
    }

    #[test]
    fn only_the_active_profiles_entry_is_read_sorted_by_key() {
        let metadata = json!({ "profile_args": {
            "workflow": { "finish": "pr", "approve": "on", "models": "mixed" },
            "deepwork": { "approve": "off" }
        }});
        assert_eq!(
            args(metadata.clone(), Some("workflow")).as_deref(),
            Some("approve=on finish=pr models=mixed")
        );
        assert_eq!(
            args(metadata.clone(), Some("deepwork")).as_deref(),
            Some("approve=off")
        );
        assert_eq!(args(metadata, Some("tech-lead")), None, "absent entry");
    }

    #[test]
    fn no_profile_no_key_or_a_non_object_entry_gives_none() {
        let metadata = json!({ "profile_args": { "workflow": { "approve": "on" } } });
        assert_eq!(args(metadata, None), None); // no agent on the turn (none chosen, or shed by an explicit prompt)
        assert_eq!(args(json!({}), Some("workflow")), None);
        assert_eq!(args(json!({ "profile_args": "x" }), Some("workflow")), None);
        assert_eq!(
            args(
                json!({ "profile_args": { "workflow": "approve=on" } }),
                Some("workflow")
            ),
            None
        );
        assert_eq!(
            args(
                json!({ "profile_args": { "workflow": null } }),
                Some("workflow")
            ),
            None
        );
    }

    #[test]
    fn a_cleared_entry_and_an_empty_value_are_told() {
        assert_eq!(
            args(
                json!({ "profile_args": { "workflow": {} } }),
                Some("workflow")
            )
            .as_deref(),
            Some("none")
        );
        assert_eq!(
            args(
                json!({ "profile_args": { "workflow": { "budget_tokens": "" } } }),
                Some("workflow")
            )
            .as_deref(),
            Some("budget_tokens=")
        );
    }

    #[test]
    fn malformed_pairs_are_dropped() {
        let metadata = json!({ "profile_args": { "workflow": {
            "approve": "on",
            "Bad": "x", "1st": "x", "has-dash": "x", "": "x",
            "k_with_33_chars_xxxxxxxxxxxxxxxxx": "x", "k_with_32_chars_xxxxxxxxxxxxxxxx": "x",
            "spaced": "a b", "newline": "a\nb", "quote": "a\"b", "long": "v".repeat(65),
            "number": 3, "flag": true, "nested": { "a": "b" }, "nil": null,
            "max_len_value": "v".repeat(64)
        }}});
        assert_eq!(
            args(metadata, Some("workflow")),
            Some(format!(
                "approve=on k_with_32_chars_xxxxxxxxxxxxxxxx=x max_len_value={}",
                "v".repeat(64)
            ))
        );
        let all_bad = json!({ "profile_args": { "workflow": { "spaced": "a b", "n": 1 } } });
        assert_eq!(args(all_bad, Some("workflow")).as_deref(), Some("none"));
    }

    #[test]
    fn at_most_sixteen_pairs_the_first_by_key() {
        let entry: Map<String, Value> = (1..=17)
            .rev()
            .map(|i| (format!("k{i:02}"), json!("v")))
            .collect();
        let line = args(
            json!({ "profile_args": { "workflow": entry } }),
            Some("workflow"),
        )
        .unwrap();
        assert_eq!(line.split(' ').count(), 16);
        assert!(
            line.starts_with("k01=v ") && line.ends_with("k16=v"),
            "{line}"
        );
    }

    #[test]
    fn the_model_is_told_the_args_or_that_they_were_cleared() {
        assert_eq!(
            runtime_line("approve=on finish=pr"),
            "Composer args: approve=on finish=pr (run settings the person picked in this chat's \
             composer). Read them as an `args:` line on a message of theirs that starts a goal; \
             an arg typed in that message wins. They change no work already running."
        );
        assert_eq!(
            runtime_line("none"),
            "Composer args: none (the person cleared their composer settings)."
        );
    }
}
