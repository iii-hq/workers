//! `widgets.json`: what this worker knows of the widgets that exist. Of the
//! iii app's own, everything; of a worker's, what its declaration does not say:
//! which questions it answers, the words to find it by, and its settings as
//! one sentence. Of both, what somebody could ask with it in sight.
//!
//! `tests/declared.mjs` holds the second part against what the workers of this
//! repository declare.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

/// One of the iii app's own widgets: a `WidgetKind` of its `HomeLayout.kt`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuiltIn {
    pub kind: String,
    /// The worker it shows, without which it is not there.
    #[serde(default)]
    pub worker: Option<String>,
    pub title: String,
    pub blurb: String,
    pub icon: String,
    pub sizes: Vec<String>,
    pub asks: Vec<String>,
    pub words: Vec<String>,
    #[serde(default)]
    pub ideas: Vec<String>,
    #[serde(default)]
    pub make: Option<String>,
    #[serde(default)]
    pub alone: bool,
}

/// What is known of a worker's widget besides its declaration.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Known {
    pub asks: Vec<String>,
    pub words: Vec<String>,
    #[serde(default)]
    pub say: Option<String>,
    /// What a person asks with it in sight, for the empty chat: the first whose
    /// `{setting}` it has. None is better than one nobody would ask.
    #[serde(default)]
    pub ideas: Vec<String>,
    /// The view it makes one want: of what answers the first of its `asks`.
    #[serde(default)]
    pub make: Option<String>,
    /// Its title says by itself what it is: "Next release", and not "Live". Any
    /// other has its worker's name with it in a sentence.
    #[serde(default)]
    pub alone: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    pub built_in: Vec<BuiltIn>,
    /// By kind, `<ns>/<widgetId>`.
    pub declared: BTreeMap<String, Known>,
}

pub static TABLE: LazyLock<Table> = LazyLock::new(|| {
    serde_json::from_str(include_str!("widgets.json")).expect("widgets.json is the table")
});

/// The questions a widget can answer: does something wait for me, is it
/// healthy, what is running now, code, data, and the machine.
pub const ASKS: [&str; 6] = ["me", "ok", "run", "code", "data", "machine"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_can_be_found_and_asked_for() {
        let own = TABLE.built_in.iter();
        let own = own.map(|widget| (&widget.kind, &widget.asks, &widget.words));
        let declared = TABLE.declared.iter();
        let declared = declared.map(|(kind, known)| (kind, &known.asks, &known.words));
        for (kind, asks, words) in own.chain(declared) {
            assert!(
                asks.iter().all(|ask| ASKS.contains(&ask.as_str())),
                "{kind}"
            );
            assert!((1..=16).contains(&words.len()), "{kind}");
            for (at, word) in words.iter().enumerate() {
                let letters = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
                assert!(word.chars().all(letters), "{kind}: {word}");
                assert!(!words[..at].contains(word), "{kind}: {word} twice");
            }
        }
    }
}
