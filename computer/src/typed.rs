//! Typed text stays in the call that carries it.
//!
//! Passwords go through `computer::act` (`text`, the characters of `press`)
//! and `computer::run` (`inputs`). Nothing else this worker writes may hold
//! them: not an event, an error, a log line, a `Debug` print, the journal, a
//! trace or a call to another worker. What is said about typed text is how
//! many characters it has ([`count`]), never which.

use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// Keys that hold while another one is pressed.
const MODIFIERS: [&str; 12] = [
    "ctrl", "control", "alt", "option", "shift", "cmd", "command", "super", "meta", "win", "altgr",
    "fn",
];

/// Keys with a name that type no character. `space` is not one: it is a
/// character of a password.
const NAMED: [&str; 26] = [
    "enter",
    "return",
    "esc",
    "escape",
    "tab",
    "backspace",
    "delete",
    "del",
    "insert",
    "up",
    "arrowup",
    "down",
    "arrowdown",
    "left",
    "arrowleft",
    "right",
    "arrowright",
    "home",
    "end",
    "pageup",
    "pgup",
    "pagedown",
    "pgdn",
    "menu",
    "pause",
    "printscreen",
];

fn is_named(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    MODIFIERS.contains(&key.as_str())
        || NAMED.contains(&key.as_str())
        || key
            .strip_prefix('f')
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (1..=24).contains(&n))
}

/// The characters one key of a `press` types.
fn letters(key: &str) -> usize {
    match key.to_ascii_lowercase().as_str() {
        "space" | "spacebar" => 1,
        _ => key.chars().count(),
    }
}

/// A shortcut has a few keys: more are not told.
const MAX_KEYS: usize = 8;

/// What a `press` is, as it may be told to others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Press {
    /// Named keys and shortcuts (`enter`, `ctrl+c`): they type nothing, and
    /// may be named.
    Keys(Vec<String>),
    /// Characters: only how many. A character with Shift or Alt is still a
    /// character (`A`, `å`); with Ctrl or Cmd it is a shortcut.
    Characters(usize),
}

impl Press {
    pub fn of(keys: &[String]) -> Self {
        let held = |names: &[&str]| {
            keys.iter()
                .any(|k| names.contains(&k.to_ascii_lowercase().as_str()))
        };
        let shortcut = held(&["ctrl", "control", "cmd", "command", "super", "meta", "win"])
            && !held(&["alt", "option", "altgr"]);
        let names = |key: &String| is_named(key) || (shortcut && letters(key) == 1);
        if keys.iter().all(names) {
            Self::Keys(keys.iter().take(MAX_KEYS).cloned().collect())
        } else {
            Self::Characters(
                keys.iter()
                    .filter(|k| !is_named(k))
                    .map(|k| letters(k))
                    .sum(),
            )
        }
    }
}

/// `1 character`, `12 characters`.
pub fn count(characters: usize) -> String {
    match characters {
        1 => "1 character".to_string(),
        n => format!("{n} characters"),
    }
}

/// How an error names a key: by its name, or not at all when it is a
/// character somebody types.
pub fn key_in_error(key: &str) -> String {
    if is_named(key) {
        format!("key '{key}'")
    } else {
        "that character".to_string()
    }
}

/// `T`, or an error that names the field and not its value: serde's own says
/// what it found (`invalid type: integer 4821`), which here is a PIN.
fn quietly<'de, D, T>(deserializer: D, expected: &str) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let value = Value::deserialize(deserializer)?;
    serde_json::from_value(value).map_err(|_| D::Error::custom(expected))
}

/// Deserializes `text`.
pub fn text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    quietly(deserializer, "`text` must be a string")
}

/// Deserializes `keys`.
pub fn keys<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Vec<String>>, D::Error> {
    quietly(deserializer, "`keys` must be an array of strings")
}

/// Deserializes a field that takes a number or numbers: text put there by
/// mistake is not repeated.
pub fn number<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    quietly(
        deserializer,
        "a field that takes a number was given something else",
    )
}

/// Deserializes `inputs`, whose values are typed.
pub fn inputs<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    quietly(deserializer, "`inputs` must be an object of strings")
}

/// Turns off the payloads iii-sdk records on every handler's span
/// (`iii.invocation.input` and `iii.invocation.output`): they would keep what
/// `computer::act` and `computer::run` type, and the pictures of the screen,
/// in the engine's trace store. Always, whatever the environment says.
///
/// # Safety
/// The entire process must be single-threaded.
pub unsafe fn disable_trace_payloads() {
    // SAFETY: the caller guarantees the process is single-threaded.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(keys: &[&str]) -> Press {
        Press::of(&keys.iter().map(|k| k.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn named_keys_and_shortcuts_keep_their_names() {
        for keys in [
            &["enter"][..],
            &["ArrowDown"],
            &["shift", "tab"],
            &["ctrl", "c"],
            &["cmd", "shift", "z"],
            &["ctrl", "space"],
            &["alt", "f4"],
        ] {
            let names = keys.iter().map(|k| k.to_string()).collect();
            assert_eq!(press(keys), Press::Keys(names));
        }
    }

    #[test]
    fn a_character_is_only_counted() {
        for keys in [
            &["h"][..],
            &["7"],
            &["é"],
            &[" "],
            &["space"],
            &["shift", "h"],
            &["option", "a"],
            // AltGr as some keyboards send it.
            &["ctrl", "alt", "q"],
        ] {
            assert_eq!(press(keys), Press::Characters(1), "{keys:?}");
        }
        // Text put in `keys` by mistake.
        assert_eq!(press(&["hunter2"]), Press::Characters(7));
        assert_eq!(press(&["ctrl", "hunter2"]), Press::Characters(7));
        assert_eq!(press(&["h", "u", "enter"]), Press::Characters(2));
    }

    #[test]
    fn an_error_names_a_key_and_never_a_character() {
        assert_eq!(key_in_error("Enter"), "key 'Enter'");
        assert_eq!(key_in_error("h"), "that character");
        assert_eq!(key_in_error("hunter2"), "that character");
    }

    #[test]
    fn a_wrong_type_is_refused_without_its_value() {
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct In {
            #[serde(default, deserialize_with = "text")]
            text: Option<String>,
            #[serde(default, deserialize_with = "keys")]
            keys: Option<Vec<String>>,
            #[serde(default, deserialize_with = "inputs")]
            inputs: std::collections::BTreeMap<String, String>,
        }
        for bad in [
            serde_json::json!({ "text": 4821 }),
            serde_json::json!({ "keys": "4821" }),
            serde_json::json!({ "keys": [4821] }),
            serde_json::json!({ "inputs": { "PIN": 4821 } }),
            serde_json::json!({ "inputs": "4821" }),
        ] {
            let error = serde_json::from_value::<In>(bad).err().unwrap().to_string();
            assert!(!error.contains("4821"), "{error}");
            assert!(error.contains("must be"), "{error}");
        }
        let ok: In =
            serde_json::from_value(serde_json::json!({ "text": "a", "keys": ["b"] })).unwrap();
        assert_eq!(ok.text.as_deref(), Some("a"));
        assert_eq!(ok.keys.unwrap(), ["b"]);
        let none: In = serde_json::from_value(serde_json::json!({ "text": null })).unwrap();
        assert!(none.text.is_none());
    }

    #[test]
    fn counts_read_as_words() {
        assert_eq!(count(1), "1 character");
        assert_eq!(count(27), "27 characters");
    }
}
