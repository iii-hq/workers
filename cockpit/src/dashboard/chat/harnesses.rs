//! What the "Who" screen says of each harness: whether it can start, whether
//! it is told of the Dashboard, and how far the four lines hold it. In words of
//! this worker, so that every app says the same, and no more than is true.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::III;
use crate::dashboard::words::line;

/// Characters of a name, and of what is to be done about a harness.
const MAX_NAME: usize = 48;
const MAX_DETAIL: usize = 200;

/// How it learns of the Dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Knows {
    /// This worker tells it when the chat starts.
    Told,
    /// It knows of iii, and nothing of the Dashboard.
    Note,
}

/// How far the four lines hold it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Holds {
    /// Every call.
    All,
    /// What it calls on this engine.
    Calls,
    /// It does what the lines let it do by itself, and cannot ask.
    Partly,
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Harness {
    pub id: String,
    pub name: String,
    /// `ready`, `sign_in`, `install` or `soon`: only a ready one starts.
    pub state: String,
    /// What to do about the state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub knows: Knows,
    /// `knows` as a sentence for the screen.
    pub knows_words: String,
    pub holds: Holds,
    /// `holds` as a sentence for the screen.
    pub words: String,
    /// Why nothing holds one that could be held: a rule of the person's in it.
    /// Part of `words`.
    #[serde(skip)]
    #[schemars(skip)]
    pub lifted: Option<String>,
}

impl Harness {
    /// Whether nothing holds it to the four lines, as the screen says. `None`:
    /// it is only starting, and says nothing of it yet.
    pub fn unheld(&self) -> Option<bool> {
        (self.state != "soon").then_some(self.holds == Holds::None)
    }
}

/// A harness by its id, for a sentence about one that nobody lists now:
/// "Claude Code" for `claude-code`, "Gemini" for `acp-gemini`.
pub fn name_of(id: &str) -> String {
    if id == III {
        return id.to_string();
    }
    let words = id.strip_prefix("acp-").unwrap_or(id).split('-');
    let words = words.filter(|word| !word.is_empty()).map(|word| {
        let (first, rest) = word.split_at(word.chars().next().map_or(0, char::len_utf8));
        first.to_uppercase() + rest
    });
    line(&words.collect::<Vec<_>>().join(" "), MAX_NAME)
}

/// Those of `harness::harnesses::list`, in its order.
pub fn of(answer: &Value) -> Vec<Harness> {
    let entries = answer["harnesses"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    // A harness worker that knows of limits says so of its own loop.
    let asks = entries
        .iter()
        .any(|entry| entry["id"] == III && entry["capabilities"]["limits"] == true);
    let each = entries.iter().filter(|entry| entry["id"].is_string());
    each.map(|entry| one(entry, asks)).collect()
}

fn one(entry: &Value, asks: bool) -> Harness {
    let text = |key: &str, most| line(entry[key].as_str().unwrap_or_default(), most);
    let has = |capability: &str| asks && entry["capabilities"][capability] == true;
    let id = text("id", 64);
    let name = Some(text("name", MAX_NAME)).filter(|name| !name.is_empty());
    let name = name.unwrap_or_else(|| name_of(&id));
    let own = id == III;
    let lifted = Some(text("limits_detail", MAX_DETAIL)).filter(|why| asks && !why.is_empty());
    let knows = match own || has("instructions") {
        true => Knows::Told,
        false => Knows::Note,
    };
    let (holds, words) = match (own, asks) {
        (true, true) => (Holds::All, "The engine checks every call.".to_string()),
        (true, false) => (
            Holds::Partly,
            "Update the harness: until then it can't ask, so it only does what it may do by itself."
                .to_string(),
        ),
        (false, _) if has("limits") => (
            Holds::Calls,
            format!(
                "The engine checks what it calls here. Other commands ask by {name}'s own rules."
            ),
        ),
        (false, false) => (
            Holds::None,
            format!(
                "Update the harness: until then these four lines don't hold {name}."
            ),
        ),
        (false, true) => (
            Holds::None,
            match &lifted {
                Some(why) => format!("{why} So these four lines don't hold it."),
                None => {
                    format!("{name} decides by itself what it runs. These four lines don't hold it.")
                }
            },
        ),
    };
    let knows_words = match knows {
        Knows::Told => {
            "The cockpit worker tells it how the Dashboard works when the chat starts.".to_string()
        }
        Knows::Note if asks => {
            let worker = text("worker", 64);
            format!(
                "It isn't told about the Dashboard here. An update of {worker} may change that."
            )
        }
        Knows::Note => "It isn't told about the Dashboard yet.".to_string(),
    };
    Harness {
        id,
        name,
        state: text("state", 16),
        detail: Some(text("detail", MAX_DETAIL)).filter(|detail| !detail.is_empty()),
        knows,
        knows_words,
        holds,
        words,
        lifted,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn list(iii: Value) -> Value {
        json!({ "default": "iii", "harnesses": [
            { "id": "iii", "name": "iii", "worker": "harness", "state": "ready", "capabilities": iii },
            { "id": "claude-code", "name": "Claude Code", "worker": "provider-claude-code",
              "state": "sign_in", "detail": "Run `claude`\nand sign in",
              "capabilities": { "instructions": true, "limits": true } },
            { "id": "acp-gemini", "name": "Gemini", "worker": "acp-client", "state": "ready",
              "capabilities": { "instructions": true, "limits": false } },
            { "id": "acp-old", "name": "Old", "worker": "acp-client", "state": "ready",
              "capabilities": { "stop": true } },
        ] })
    }

    fn said(iii: Value) -> Vec<(String, Knows, Holds)> {
        let all = of(&list(iii));
        let each = all.into_iter();
        each.map(|one| (one.id, one.knows, one.holds)).collect()
    }

    #[test]
    fn each_says_what_it_is_told_and_what_holds_it() {
        let now = said(json!({ "instructions": true, "limits": true }));
        assert_eq!(
            now,
            [
                ("iii".into(), Knows::Told, Holds::All),
                ("claude-code".into(), Knows::Told, Holds::Calls),
                ("acp-gemini".into(), Knows::Told, Holds::None),
                ("acp-old".into(), Knows::Note, Holds::None),
            ]
        );
        let all = of(&list(json!({ "limits": true })));
        assert_eq!(all[1].detail.as_deref(), Some("Run `claude` and sign in"));
        assert_eq!(all[1].state, "sign_in");
        assert_eq!(
            all[1].words,
            "The engine checks what it calls here. Other commands ask by Claude Code's own rules."
        );
        assert_eq!(
            all[3].knows_words,
            "It isn't told about the Dashboard here. An update of acp-client may change that."
        );
    }

    #[test]
    fn a_rule_that_lets_one_past_the_lines_is_named() {
        let why = "Your Codex rule \"iii call\" lets it call functions without asking.";
        let mut all = list(json!({ "limits": true }));
        all["harnesses"][2]["limits_detail"] = json!(why);
        let one = of(&all).remove(2);
        assert_eq!((one.holds, one.unheld()), (Holds::None, Some(true)));
        assert_eq!(
            one.words,
            format!("{why} So these four lines don't hold it.")
        );
        assert_eq!(one.lifted.as_deref(), Some(why));
        // Behind an older harness worker that is not what is missing.
        all["harnesses"][0]["capabilities"] = json!({});
        let one = of(&all).remove(2);
        assert!(one.words.starts_with("Update the harness"));
        assert_eq!(one.lifted, None);
    }

    #[test]
    fn one_that_is_gone_still_has_a_name() {
        for (id, name) in [
            ("claude-code", "Claude Code"),
            ("codex", "Codex"),
            ("acp-gemini", "Gemini"),
            ("iii", "iii"),
            ("acp-", ""),
        ] {
            assert_eq!(name_of(id), name);
        }
    }

    /// The harness does not hand out what it does not know of, whatever its
    /// workers declare.
    #[test]
    fn behind_an_older_harness_nobody_is_held() {
        let before = said(json!({ "model": true }));
        assert_eq!(before[0], ("iii".into(), Knows::Told, Holds::Partly));
        for (id, knows, holds) in &before[1..] {
            assert_eq!((*knows, *holds), (Knows::Note, Holds::None), "{id}");
        }
        assert_eq!(of(&json!({})), []);
    }
}
