//! A project's icon, as a person sets it: an emoji, a symbol in the project's
//! colour, or a picture. A project without one is the folder in its colour.
//!
//! A picture is kept in the store itself, small, so it outlives the file it
//! came from. The list names only its version: the bytes would otherwise go
//! out with every list, also to the agents that read it. Clients fetch them
//! once per version with `harness::projects::icon`.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::error::HarnessError;

/// The kinds this harness takes, for a client to look at before it offers one.
pub const KINDS: [&str; 3] = ["emoji", "symbol", "picture"];
/// A picture's data URL, in bytes. 128 by 128 pixels take a few thousand.
pub const MAX_PICTURE_BYTES: usize = 48 * 1024;
const MAX_EMOJI_BYTES: usize = 64;
const MAX_SYMBOL_CHARS: usize = 40;
/// How the base64 of each format begins: what the bytes are, whatever the
/// media type beside them says.
const PICTURES: [(&str, &str); 3] = [
    ("data:image/png;base64,", "iVBORw0KGgo"),
    ("data:image/jpeg;base64,", "/9j/"),
    ("data:image/webp;base64,", "UklGR"),
];

/// The icon as stored. `{kind: "none"}` takes it away, which is `Null`.
pub fn validate(icon: &Value) -> Result<Value, HarnessError> {
    let text = |key: &str| icon.get(key).and_then(Value::as_str).unwrap_or_default();
    match text("kind") {
        "none" => Ok(Value::Null),
        "emoji" if is_emoji(text("emoji")) => {
            Ok(json!({ "kind": "emoji", "emoji": text("emoji") }))
        }
        "emoji" => Err(bad("Choose one emoji.")),
        "symbol" if is_symbol(text("name")) => {
            Ok(json!({ "kind": "symbol", "name": text("name") }))
        }
        "symbol" => Err(bad("Choose a symbol by its name.")),
        "picture" => picture(text("data")),
        _ => Err(bad("An icon is an emoji, a symbol or a picture.")),
    }
}

fn picture(data: &str) -> Result<Value, HarnessError> {
    if data.len() > MAX_PICTURE_BYTES {
        return Err(bad(&format!(
            "The picture is too large: at most {} KB.",
            MAX_PICTURE_BYTES / 1024
        )));
    }
    let body = PICTURES.iter().find_map(|(head, start)| {
        data.strip_prefix(head)
            .filter(|body| body.starts_with(start))
    });
    let is_base64 = |body: &&str| {
        let digits = body.trim_end_matches('=');
        body.len() - digits.len() <= 2
            && digits
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'/')
    };
    if body.filter(is_base64).is_none() {
        return Err(bad("A picture is a PNG, a JPEG or a WebP."));
    }
    Ok(json!({ "kind": "picture", "version": version(data), "data": data }))
}

/// Eight characters that change with the picture.
fn version(data: &str) -> String {
    let hash = Sha256::digest(data.as_bytes());
    hash.iter()
        .take(4)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The icon as the list answers it: a picture without its bytes.
pub fn shown(icon: &Value) -> Value {
    let mut icon = icon.clone();
    if let Some(icon) = icon.as_object_mut() {
        icon.remove("data");
    }
    icon
}

/// A stored picture's bytes, as a data URL, checked once more: the file can
/// have been written by hand.
pub fn picture_of(icon: &Value) -> Option<(String, String)> {
    let stored = validate(icon).ok()?;
    let part = |key: &str| stored.get(key)?.as_str().map(str::to_string);
    Some((part("version")?, part("data")?))
}

/// One emoji, as far as that can be told without a table of them: short, no
/// space, no letter of a script (some emoji count as letters, "🅰️"), and
/// something beyond ASCII ("1️⃣" begins with a digit).
fn is_emoji(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_EMOJI_BYTES
        && !text.is_ascii()
        && !text
            .chars()
            .any(|c| (c < '\u{2000}' && c.is_alphabetic()) || c.is_whitespace() || c.is_control())
}

/// A symbol's name in the clients' icon set (`folder-code`). One a client
/// doesn't know is drawn as the folder.
fn is_symbol(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_SYMBOL_CHARS
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn bad(message: &str) -> HarnessError {
    HarnessError::rejected(
        "bad_icon",
        message,
        json!({ "kinds": KINDS, "max_picture_bytes": MAX_PICTURE_BYTES }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUg==";

    #[test]
    fn keeps_what_it_knows_and_nothing_else() {
        let emoji = json!({ "kind": "emoji", "emoji": "🦆", "more": 1 });
        assert_eq!(
            validate(&emoji).unwrap(),
            json!({ "kind": "emoji", "emoji": "🦆" })
        );
        for emoji in ["👩‍💻", "1️⃣", "🇨🇭", "❤️", "🅰️"] {
            let icon = json!({ "kind": "emoji", "emoji": emoji });
            assert_eq!(validate(&icon).unwrap(), icon, "{emoji}");
        }
        let symbol = json!({ "kind": "symbol", "name": "folder-code" });
        assert_eq!(validate(&symbol).unwrap(), symbol);
        assert_eq!(validate(&json!({ "kind": "none" })).unwrap(), Value::Null);
    }

    #[test]
    fn refuses_the_rest() {
        let large = format!("{PNG}{}", "A".repeat(MAX_PICTURE_BYTES));
        for icon in [
            json!({}),
            json!("🦆"),
            json!({ "kind": "video" }),
            json!({ "kind": "emoji", "emoji": "" }),
            json!({ "kind": "emoji", "emoji": "duck" }),
            json!({ "kind": "emoji", "emoji": "🦆 duck" }),
            json!({ "kind": "emoji", "emoji": "🦆".repeat(17) }),
            json!({ "kind": "symbol", "name": "../x" }),
            json!({ "kind": "symbol", "name": "" }),
            json!({ "kind": "picture" }),
            json!({ "kind": "picture", "data": "https://example.com/logo.png" }),
            json!({ "kind": "picture", "data": "data:image/svg+xml;base64,PHN2Zz4=" }),
            // A PNG by its name only.
            json!({ "kind": "picture", "data": "data:image/png;base64,PHN2Zz4=" }),
            json!({ "kind": "picture", "data": format!("{PNG}\"><script>") }),
            json!({ "kind": "picture", "data": large }),
        ] {
            let refused = validate(&icon).unwrap_err().to_string();
            assert!(refused.contains("bad_icon"), "{icon}: {refused}");
        }
    }

    #[test]
    fn a_picture_is_listed_by_its_version_only() {
        let stored = validate(&json!({ "kind": "picture", "data": PNG })).unwrap();
        let listed = shown(&stored);
        assert!(listed.get("data").is_none());
        let (version, data) = picture_of(&stored).unwrap();
        assert_eq!(listed, json!({ "kind": "picture", "version": version }));
        assert_eq!(data, PNG);
        assert_eq!(picture_of(&json!({ "kind": "emoji", "emoji": "🦆" })), None);
        assert_eq!(picture_of(&Value::Null), None);
    }
}
