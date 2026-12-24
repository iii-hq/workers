//! One key of a Claude Code settings file, changed in place: every other
//! byte stays as it was (the person's order and indentation), a link is
//! written at its target (tmux shares one file between accounts; a dotfiles
//! repository may hold it), and a file someone else changed meanwhile is
//! read again.

use std::path::Path;

use serde_json::Value;

use crate::cli::rules::{SETTINGS_TRIES, holds, replace_file, rules_lock, settings_target};

/// Rewrites the settings file `path` with what `change` makes of its bytes
/// (`None`: no file). `change` answers `Ok(None)` when nothing has to
/// change. Answers whether it wrote.
pub fn rewrite(
    path: &Path,
    change: impl Fn(Option<&[u8]>) -> Result<Option<Vec<u8>>, String>,
) -> Result<bool, String> {
    let path = &settings_target(path);
    let _lock = rules_lock();
    for _ in 0..SETTINGS_TRIES {
        let before = match std::fs::read(path) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("{} could not be read ({e})", path.display())),
        };
        let Some(after) =
            change(before.as_deref()).map_err(|e| format!("{} {e}", path.display()))?
        else {
            return Ok(false);
        };
        match replace_file(path, &after, || holds(path, before.as_deref())) {
            Ok(true) => return Ok(true),
            Ok(false) => continue,
            Err(e) => return Err(format!("{} could not be written ({e})", path.display())),
        }
    }
    Err(format!(
        "{} kept changing while it was written",
        path.display()
    ))
}

/// A settings file's bytes (`None`: no file) with `key` set to `value`;
/// `Ok(None)` when it holds that already. Every other byte stays as it was:
/// a new key goes in as the first line of the object, and a key with
/// another value gets `value` in place of that value. A file where that
/// cannot be done and checked (the result parsed back is the same object
/// with the key set) is left alone, with why.
pub fn with_key(
    settings: Option<&[u8]>,
    key: &str,
    value: &Value,
) -> Result<Option<Vec<u8>>, String> {
    let fresh = || format!("{{\n  \"{key}\": {value}\n}}\n").into_bytes();
    let Some((text, parsed)) = object_of(settings)? else {
        return Ok(Some(fresh()));
    };
    let mut expected = parsed.clone();
    expected[key] = value.clone();
    // The same object with the key set, or nothing written.
    let checked = |out: String| match serde_json::from_str::<Value>(&out) {
        Ok(check) if check == expected => Ok(Some(out.into_bytes())),
        _ => Err(format!(
            "could not take {key} without other changes; set it to {value} by hand"
        )),
    };
    match parsed.get(key) {
        Some(set) if set == value => return Ok(None),
        Some(_) => {
            let out = values_of(text, key).find_map(|(_, start, end)| {
                let out = format!("{}{value}{}", &text[..start], &text[end..]);
                serde_json::from_str::<Value>(&out)
                    .is_ok_and(|v| v == expected)
                    .then_some(out)
            });
            return checked(out.unwrap_or_default());
        }
        None if parsed.as_object().is_some_and(|o| o.is_empty()) => return Ok(Some(fresh())),
        None => {}
    }
    let Some(brace) = text.find('{') else {
        return checked(String::new());
    };
    let rest = &text[brace + 1..];
    let gap = &rest[..rest.len() - rest.trim_start().len()];
    // As far in as the file's first key, on a line of its own if that is.
    let line = format!("{gap}\"{key}\": {value},");
    checked(format!("{}{line}{rest}", &text[..=brace]))
}

/// A settings file's bytes without `key`; `Ok(None)` when it does not hold
/// it. Every other byte stays: the key goes with its own comma and the line
/// it leaves empty, so [`with_key`] undone is the file as it was.
pub fn without_key(settings: Option<&[u8]>, key: &str) -> Result<Option<Vec<u8>>, String> {
    let Some((text, parsed)) = object_of(settings)? else {
        return Ok(None);
    };
    if parsed.get(key).is_none() {
        return Ok(None);
    }
    let mut expected = parsed.clone();
    if let Some(object) = expected.as_object_mut() {
        object.remove(key);
    }
    values_of(text, key)
        .find_map(|(at, _, end)| {
            let after = text[end..].trim_start();
            let out = if let Some(next) = after.strip_prefix(',') {
                // The next key takes its place.
                format!("{}{}", &text[..at], next.trim_start())
            } else {
                // The last one: the comma before it goes with it.
                let before = text[..at].trim_end();
                format!(
                    "{}{}",
                    before.strip_suffix(',').unwrap_or(before),
                    &text[end..]
                )
            };
            serde_json::from_str::<Value>(&out)
                .is_ok_and(|v| v == expected)
                .then_some(out.into_bytes())
        })
        .map(Some)
        .ok_or_else(|| format!("could not lose {key} without other changes; remove it by hand"))
}

/// What a settings file's bytes (`None`: no file) have for `key`: Null for
/// nothing.
pub fn value_of(settings: Option<&[u8]>, key: &str) -> Result<Value, String> {
    Ok(object_of(settings)?.map_or(Value::Null, |(_, object)| object[key].clone()))
}

/// The text and the object of a settings file; None for no file and an
/// empty one.
fn object_of(settings: Option<&[u8]>) -> Result<Option<(&str, Value)>, String> {
    let Some(bytes) = settings else {
        return Ok(None);
    };
    let text = std::str::from_utf8(bytes).map_err(|_| "is not UTF-8".to_string())?;
    if text.trim().is_empty() {
        return Ok(None);
    }
    let parsed: Value = serde_json::from_str(text).map_err(|e| format!("is not JSON ({e})"))?;
    if !parsed.is_object() {
        return Err("is not a JSON object".into());
    }
    Ok(Some((text, parsed)))
}

/// Each `"key": value` of `text`, wherever it is: where the key starts, and
/// its value's start and end. The caller finds the object's own one by what
/// a change of it gives.
fn values_of<'a>(text: &'a str, key: &str) -> impl Iterator<Item = (usize, usize, usize)> + 'a {
    let key = format!("\"{key}\"");
    let mut from = 0;
    std::iter::from_fn(move || {
        while let Some(found) = text[from..].find(&key) {
            let at = from + found;
            let after = at + key.len();
            from = after;
            let Some(colon) = text[after..].trim_start().strip_prefix(':') else {
                continue;
            };
            let start = text.len() - colon.trim_start().len();
            let mut values =
                serde_json::Deserializer::from_str(&text[start..]).into_iter::<Value>();
            if !matches!(values.next(), Some(Ok(_))) {
                continue;
            }
            return Some((at, start, start + values.byte_offset()));
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const KEY: &str = "crossSessionInbound";

    fn set(text: &str) -> String {
        let out = with_key(Some(text.as_bytes()), KEY, &json!("accept")).unwrap();
        String::from_utf8(out.expect("a change")).unwrap()
    }

    fn unset(text: &str) -> String {
        let out = without_key(Some(text.as_bytes()), KEY).unwrap();
        String::from_utf8(out.expect("a change")).unwrap()
    }

    // Prevents: a person's settings file reformatted, or left with a trace
    // of the key once it is turned off again.
    #[test]
    fn a_key_set_and_unset_leaves_the_file_as_it_was() {
        for text in [
            "{\n  \"model\": \"opus\",\n  \"env\": { \"A\": \"1\" }\n}\n",
            "{\n\t\"model\":\"opus\"\n}",
            "{\"model\":\"opus\",\"theme\":\"dark\"}",
            "{ \"env\": {\"crossSessionInbound\": \"hold\"} }\n",
            "\n{\r\n    \"z\": [1, 2,3],\r\n    \"a\": null\r\n}\r\n",
        ] {
            let on = set(text);
            let mut expected: Value = serde_json::from_str(text).unwrap();
            expected[KEY] = json!("accept");
            assert_eq!(serde_json::from_str::<Value>(&on).unwrap(), expected);
            assert_eq!(unset(&on), text);
        }
    }

    // Prevents: only a key the worker wrote itself, on the first line, being
    // removable.
    #[test]
    fn a_key_goes_from_wherever_it_is() {
        assert_eq!(
            unset("{\n  \"a\": 1,\n  \"crossSessionInbound\": \"accept\"\n}\n"),
            "{\n  \"a\": 1\n}\n"
        );
        assert_eq!(
            unset("{\n  \"a\": 1,\n  \"crossSessionInbound\": \"accept\",\n  \"b\": 2\n}\n"),
            "{\n  \"a\": 1,\n  \"b\": 2\n}\n"
        );
        assert_eq!(
            unset("{\n  \"crossSessionInbound\": \"accept\"\n}\n"),
            "{\n}\n"
        );
        // The key's name in a value, or in an object inside, is not it.
        assert_eq!(
            unset(
                "{\"note\": \"crossSessionInbound\", \"x\": {\"crossSessionInbound\": \"accept\"}, \"crossSessionInbound\": \"accept\"}"
            ),
            "{\"note\": \"crossSessionInbound\", \"x\": {\"crossSessionInbound\": \"accept\"}}"
        );
        assert_eq!(without_key(Some(b"{\"a\": 1}"), KEY), Ok(None));
        assert_eq!(without_key(None, KEY), Ok(None));
    }

    #[test]
    fn a_file_that_is_no_settings_file_is_left_alone() {
        for text in ["[1]", "{oops", "\"x\""] {
            assert!(with_key(Some(text.as_bytes()), KEY, &json!("accept")).is_err());
            assert!(without_key(Some(text.as_bytes()), KEY).is_err());
        }
        assert_eq!(set(""), "{\n  \"crossSessionInbound\": \"accept\"\n}\n");
        assert_eq!(set("{}"), "{\n  \"crossSessionInbound\": \"accept\"\n}\n");
        assert_eq!(
            set("{\"crossSessionInbound\": \"hold\"}"),
            "{\"crossSessionInbound\": \"accept\"}"
        );
        assert_eq!(
            with_key(
                Some(b"{\"crossSessionInbound\":\"accept\"}"),
                KEY,
                &json!("accept")
            ),
            Ok(None)
        );
    }
}
