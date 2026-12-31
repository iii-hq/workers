//! Keyboard HID usages (US layout), and the key commands that type a text or
//! press a chord.

use serde_json::{Value, json};

pub const SHIFT: u32 = 0xe1;

/// HID usage (keyboard page) of a named key or a single US-layout character,
/// and whether the character needs Shift.
pub fn key_usage(key: &str) -> Option<(u32, bool)> {
    let named = match key.to_ascii_lowercase().as_str() {
        "enter" | "return" => Some(0x28),
        "escape" | "esc" => Some(0x29),
        "backspace" => Some(0x2a),
        "tab" => Some(0x2b),
        "space" => Some(0x2c),
        "delete" => Some(0x4c),
        "right" | "arrowright" => Some(0x4f),
        "left" | "arrowleft" => Some(0x50),
        "down" | "arrowdown" => Some(0x51),
        "up" | "arrowup" => Some(0x52),
        "home" => Some(0x4a),
        "end" => Some(0x4d),
        "pageup" => Some(0x4b),
        "pagedown" => Some(0x4e),
        "cmd" | "command" | "meta" => Some(0xe3),
        "ctrl" | "control" => Some(0xe0),
        "alt" | "option" => Some(0xe2),
        "shift" => Some(SHIFT),
        _ => None,
    };
    if let Some(usage) = named {
        return Some((usage, false));
    }
    let mut chars = key.chars();
    let (c, None) = (chars.next()?, chars.next()) else {
        return None;
    };
    char_usage(c)
}

fn char_usage(c: char) -> Option<(u32, bool)> {
    const UNSHIFTED: &str = "-=[]\\;'`,./";
    const SHIFTED: &str = "_+{}|:\"~<>?";
    const PUNCT: [u32; 11] = [
        0x2d, 0x2e, 0x2f, 0x30, 0x31, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38,
    ];
    const DIGIT_SHIFTED: &str = ")!@#$%^&*(";
    Some(match c {
        'a'..='z' => (0x04 + (c as u32 - 'a' as u32), false),
        'A'..='Z' => (0x04 + (c as u32 - 'A' as u32), true),
        '1'..='9' => (0x1e + (c as u32 - '1' as u32), false),
        '0' => (0x27, false),
        ' ' => (0x2c, false),
        '\n' => (0x28, false),
        '\t' => (0x2b, false),
        _ => {
            if let Some(i) = UNSHIFTED.find(c) {
                (PUNCT[i], false)
            } else if let Some(i) = SHIFTED.find(c) {
                (PUNCT[i], true)
            } else {
                let i = DIGIT_SHIFTED.find(c)?;
                (if i == 0 { 0x27 } else { 0x1e + i as u32 - 1 }, true)
            }
        }
    })
}

/// Key down/up commands typing `text`, or `None` when some character has no
/// US-keyboard key (the caller pastes it instead).
pub fn type_commands(text: &str) -> Option<Vec<Value>> {
    let mut out = Vec::new();
    for c in text.chars() {
        let (usage, shift) = char_usage(c)?;
        if shift {
            out.push(key(SHIFT, "down"));
        }
        out.push(key(usage, "down"));
        out.push(key(usage, "up"));
        if shift {
            out.push(key(SHIFT, "up"));
        }
    }
    Some(out)
}

/// A chord (`["cmd", "v"]`): every key down in order, then up in reverse.
pub fn chord_commands(keys: &[String]) -> Result<Vec<Value>, String> {
    let mut usages = Vec::new();
    for k in keys {
        // It may be something typed: it is not repeated.
        let (usage, shift) = key_usage(k).ok_or(
            "unknown key: each is a name (enter, esc, tab, up, cmd, …) or one character of a US keyboard",
        )?;
        if shift && !usages.contains(&SHIFT) {
            usages.push(SHIFT);
        }
        usages.push(usage);
    }
    if usages.is_empty() {
        return Err("keys is empty".into());
    }
    let mut out: Vec<Value> = usages.iter().map(|u| key(*u, "down")).collect();
    out.extend(usages.iter().rev().map(|u| key(*u, "up")));
    Ok(out)
}

fn key(usage: u32, phase: &str) -> Value {
    json!({ "op": "key", "usage": usage, "phase": phase })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_key_is_not_repeated() {
        for key in ["é", "e\u{301}", "made-up-Passw0rd"] {
            let told = chord_commands(&["cmd".into(), key.into()]).unwrap_err();
            assert!(told.starts_with("unknown key: "), "{told}");
            assert!(!told.contains(key), "{told}");
        }
    }

    #[test]
    fn letters_digits_and_symbols_map_to_us_usages() {
        assert_eq!(key_usage("a"), Some((0x04, false)));
        assert_eq!(key_usage("Z"), Some((0x1d, true)));
        assert_eq!(key_usage("0"), Some((0x27, false)));
        assert_eq!(key_usage("!"), Some((0x1e, true)));
        assert_eq!(key_usage(")"), Some((0x27, true)));
        assert_eq!(key_usage("?"), Some((0x38, true)));
        assert_eq!(key_usage("Enter"), Some((0x28, false)));
        assert_eq!(key_usage("é"), None);
    }

    #[test]
    fn typing_wraps_shifted_characters() {
        let cmds = type_commands("aB").unwrap();
        let usages: Vec<(u64, &str)> = cmds
            .iter()
            .map(|c| (c["usage"].as_u64().unwrap(), c["phase"].as_str().unwrap()))
            .collect();
        assert_eq!(
            usages,
            vec![
                (0x04, "down"),
                (0x04, "up"),
                (0xe1, "down"),
                (0x05, "down"),
                (0x05, "up"),
                (0xe1, "up")
            ]
        );
        assert!(type_commands("olá").is_none());
    }

    #[test]
    fn chords_release_in_reverse() {
        let cmds = chord_commands(&["cmd".into(), "v".into()]).unwrap();
        let phases: Vec<(u64, &str)> = cmds
            .iter()
            .map(|c| (c["usage"].as_u64().unwrap(), c["phase"].as_str().unwrap()))
            .collect();
        assert_eq!(
            phases,
            vec![(0xe3, "down"), (0x19, "down"), (0x19, "up"), (0xe3, "up")]
        );
        assert!(chord_commands(&["hyper".into()]).is_err());
    }
}
