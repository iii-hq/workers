//! What `serve-emu` reads on its input line: one JSON object for each gesture,
//! key or text. Android has its own numbers for keys.

use iii_device_control::keys;
use serde_json::{Value, json};

use crate::input::{Screen, position};

/// `serve-emu` cuts a longer text off (`MAX_TEXT_BYTES`).
const TEXT: usize = 300;
/// It holds 128 messages in line, and drops what comes after.
const AT_ONCE: usize = 100;

const ENTER: u32 = 0x28;
const ESCAPE: u32 = 0x29;
const TAB: u32 = 0x2b;

/// The commands that type `text`. Android has a key for the letters of a US
/// keyboard only, and would leave out the others without a word.
pub fn text(text: &str) -> Result<Vec<Value>, String> {
    if keys::type_commands(text).is_none() {
        return Err("Android takes only letters a US keyboard has".into());
    }
    let mut commands = Vec::new();
    let mut piece = String::new();
    let flush = |piece: &mut String, commands: &mut Vec<Value>| {
        if !piece.is_empty() {
            commands.push(json!({ "op": "text", "text": std::mem::take(piece) }));
        }
    };
    for c in text.chars() {
        let key = match c {
            '\n' => Some(ENTER),
            '\t' => Some(TAB),
            _ => None,
        };
        if key.is_some() || piece.len() >= TEXT {
            flush(&mut piece, &mut commands);
        }
        match key {
            Some(usage) => commands.extend(
                ["down", "up"].map(|phase| json!({ "op": "key", "usage": usage, "phase": phase })),
            ),
            None => piece.push(c),
        }
    }
    flush(&mut piece, &mut commands);
    if commands.len() > AT_ONCE {
        return Err("that is too long to type at once; type it in parts".into());
    }
    Ok(commands)
}

/// A command as `serve-emu` reads it; `None` for one it needs nothing for.
/// `meta` is which of Shift, Ctrl and Alt are down, as Android counts them.
pub(crate) fn message(
    cmd: &Value,
    screen: Screen,
    meta: &mut u32,
) -> Result<Option<Value>, String> {
    let phase = cmd["phase"].as_str().unwrap_or_default();
    let mut message = match cmd["op"].as_str() {
        Some("touch") => {
            if !matches!(phase, "down" | "move" | "up") {
                return Err("phase must be down, move or up".into());
            }
            let (x, y) = position(cmd, screen)?;
            json!({ "type": "touch", "action": phase, "x": x, "y": y })
        }
        Some("button") => {
            let button = match cmd["button"].as_str().unwrap_or_default() {
                name @ ("home" | "back" | "recents") => name,
                "lock" => "power",
                _ => return Err("unknown button: home, back, recents or lock".into()),
            };
            json!({ "type": button })
        }
        Some("text") => json!({ "type": "text", "text": cmd["text"] }),
        Some("key") => {
            let usage = cmd["usage"].as_u64().unwrap_or_default() as u32;
            let down = match phase {
                "down" => true,
                "up" => false,
                _ => return Err("phase must be down or up".into()),
            };
            if usage == ESCAPE {
                // As in T3 Code: what Escape does on a computer, Back does here.
                let back = json!({ "type": "back", "ack": false });
                return Ok(down.then_some(back));
            }
            let (keycode, state) = keycode(usage).ok_or("Android has no such key")?;
            if down {
                *meta |= state;
            } else {
                *meta &= !state;
            }
            json!({ "type": "key", "keycode": keycode, "action": phase, "metaState": *meta })
        }
        _ => return Err("unknown command".into()),
    };
    // Nobody reads the answers.
    message["ack"] = false.into();
    Ok(Some(message))
}

/// Android's number for a USB key, and what holding it adds to the others.
fn keycode(usage: u32) -> Option<(u32, u32)> {
    const SHIFT: u32 = 0x1 | 0x40;
    const ALT: u32 = 0x2 | 0x10;
    const CTRL: u32 = 0x1000 | 0x2000;
    let code = match usage {
        0x04..=0x1d => usage - 0x04 + 29,
        0x1e..=0x26 => usage - 0x1e + 8,
        0x27 => 7,
        ENTER => 66,
        // Backspace, and the other way.
        0x2a => 67,
        0x4c => 112,
        TAB => 61,
        0x2c => 62,
        0x2d => 69,
        0x2e => 70,
        0x2f => 71,
        0x30 => 72,
        0x31 => 73,
        0x33 => 74,
        0x34 => 75,
        0x35 => 68,
        0x36 => 55,
        0x37 => 56,
        0x38 => 76,
        // Home, Page Up, End, Page Down.
        0x4a => 122,
        0x4b => 92,
        0x4d => 123,
        0x4e => 93,
        // Right, left, down, up.
        0x4f => 22,
        0x50 => 21,
        0x51 => 20,
        0x52 => 19,
        0xe1 => return Some((59, SHIFT)),
        0xe2 => return Some((57, ALT)),
        // What Cmd does on a Mac, Ctrl does here.
        0xe0 | 0xe3 => return Some((113, CTRL)),
        _ => return None,
    };
    Some((code, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Screen = Screen {
        width: 1_000.0,
        height: 2_000.0,
        input_unavailable: false,
    };

    fn sent(cmds: &[Value]) -> Vec<Value> {
        let mut meta = 0;
        let sent = cmds.iter().map(|c| message(c, SCREEN, &mut meta).unwrap());
        sent.flatten().collect()
    }

    #[test]
    fn touches_and_buttons_are_written_as_serve_emu_reads_them() {
        let cmds = [
            json!({ "op": "touch", "phase": "down", "x": 500, "y": 500 }),
            json!({ "op": "button", "button": "lock" }),
            json!({ "op": "button", "button": "back" }),
        ];
        assert_eq!(
            sent(&cmds),
            [
                json!({ "type": "touch", "action": "down", "x": 0.5, "y": 0.25, "ack": false }),
                json!({ "type": "power", "ack": false }),
                json!({ "type": "back", "ack": false }),
            ]
        );
    }

    #[test]
    fn a_chord_says_what_is_held() {
        let chord = keys::chord_commands(&["cmd".into(), "a".into()]).unwrap();
        let sent = sent(&chord);
        let of =
            |key: &str| -> Vec<u64> { sent.iter().map(|m| m[key].as_u64().unwrap()).collect() };
        assert_eq!(of("keycode"), [113, 29, 29, 113]);
        assert_eq!(of("metaState"), [0x3000, 0x3000, 0x3000, 0]);
    }

    #[test]
    fn every_key_that_has_a_name_has_a_number() {
        for name in [
            "enter",
            "backspace",
            "tab",
            "space",
            "delete",
            "right",
            "left",
            "down",
            "up",
            "home",
            "end",
            "pageup",
            "pagedown",
            "cmd",
            "ctrl",
            "alt",
            "shift",
            "z",
            "0",
            "9",
            "/",
            "`",
        ] {
            let (usage, _) = keys::key_usage(name).unwrap();
            assert!(keycode(usage).is_some(), "{name}");
        }
        let escape = keys::chord_commands(&["escape".into()]).unwrap();
        assert_eq!(sent(&escape), [json!({ "type": "back", "ack": false })]);
    }

    #[test]
    fn a_text_goes_as_text_whole_or_not_at_all() {
        let long = "a".repeat(700);
        let texts: Vec<usize> = text(&long)
            .unwrap()
            .iter()
            .map(|c| c["text"].as_str().unwrap().len())
            .collect();
        assert_eq!(texts, [300, 300, 100]);
        let lines = text("a b\nc").unwrap();
        assert_eq!(lines[0], json!({ "op": "text", "text": "a b" }));
        assert_eq!(
            lines[1],
            json!({ "op": "key", "usage": 0x28, "phase": "down" })
        );
        assert_eq!(lines.len(), 4);
        for no in ["grüße", &"x\n".repeat(60)] {
            let refused = text(no).unwrap_err();
            assert!(!refused.contains("gr"), "{refused}");
        }
    }
}
