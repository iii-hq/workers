//! What a command types on Android: lines for the emulator's own shell, run by
//! its `input` program. Everything is decided here, so it can be tested without
//! an emulator.
//!
//! `input` moves one finger, and types what a US keyboard has. Two fingers go to
//! the emulator's console as what its touch screen reports.

use serde_json::{Value, json};

/// One `input text` at a time, so that a long text can be stopped.
const TEXT_CHUNK: usize = 40;

const CTRL: u32 = 113;
const ALT: u32 = 57;
const SHIFT: u32 = 59;

/// The shell line for a command, or `None` when there is nothing to do.
pub fn line(cmd: &Value) -> Result<Option<String>, String> {
    let phase = cmd["phase"].as_str().unwrap_or_default();
    match cmd["op"].as_str() {
        Some("touch") => {
            let action = match phase {
                "down" => "DOWN",
                "move" => "MOVE",
                "up" => "UP",
                _ => return Err("phase must be down, move or up".into()),
            };
            let at = |axis: &str| cmd[axis].as_f64().unwrap_or(0.0).max(0.0).round() as i64;
            Ok(Some(format!(
                "input motionevent {action} {} {}",
                at("x"),
                at("y")
            )))
        }
        // `input` presses and lets go at once.
        Some("button") if phase == "up" => Ok(None),
        Some("button") => {
            let name = cmd["button"].as_str().unwrap_or_default();
            let code = button(name).ok_or_else(|| {
                format!(
                    "unknown button '{name}': home, back, recents, lock, volume_up or volume_down"
                )
            })?;
            let long = if cmd["long"] == true {
                "--longpress "
            } else {
                ""
            };
            Ok(Some(format!("input keyevent {long}{code}")))
        }
        Some("keys") => {
            let codes: Vec<String> = cmd["codes"]
                .as_array()
                .into_iter()
                .flatten()
                .map(Value::to_string)
                .collect();
            let how = if codes.len() > 1 {
                "keycombination"
            } else {
                "keyevent"
            };
            Ok(Some(format!("input {how} {}", codes.join(" "))))
        }
        // Both presses at once: an accent alone would land on whatever is typed
        // next, by whomever.
        Some("letter") => {
            let presses = cmd["presses"].as_array().into_iter().flatten();
            let lines: Result<Vec<_>, _> = presses
                .map(|codes| line(&json!({ "op": "keys", "codes": codes })))
                .collect();
            let lines: Vec<String> = lines?.into_iter().flatten().collect();
            Ok(Some(format!("{{ {}; }}", lines.join(" && "))))
        }
        Some("text") => {
            let text = cmd["text"].as_str().unwrap_or_default();
            Ok(Some(format!("input text {}", quoted(&escaped(text)))))
        }
        _ => Err("unknown command".into()),
    }
}

/// Refuse a command that can't be carried out, before anything is done.
pub fn check(cmd: &Value) -> Result<(), String> {
    line(cmd).map(|_| ())
}

/// The touch screen's own units, whatever the screen's size.
const EDGE: f64 = 32767.0;

/// The screen as it is built, and how far Android has turned it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Upright {
    pub width: f64,
    pub height: f64,
    /// Quarter turns.
    pub turns: u8,
}

impl Upright {
    /// Asks Android's shell for both.
    pub const ASK: &str =
        "wm size; dumpsys window displays | grep -m1 -o 'mCurrentRotation=ROTATION_[0-9]*'";

    pub fn read(out: &str) -> Result<Self, String> {
        // `Override size` comes second and is the one in use.
        let size = out.lines().rev().find_map(|line| {
            let (_, size) = line.trim().split_once(" size: ")?;
            let (width, height) = size.split_once('x')?;
            Some((width.parse().ok()?, height.parse().ok()?))
        });
        let turns = out.lines().find_map(|line| {
            match line.trim().strip_prefix("mCurrentRotation=ROTATION_")? {
                "0" => Some(0),
                "90" => Some(1),
                "180" => Some(2),
                "270" => Some(3),
                _ => None,
            }
        });
        match (size, turns) {
            (Some((width, height)), Some(turns)) if width > 0.0 && height > 0.0 => Ok(Self {
                width,
                height,
                turns,
            }),
            _ => Err("two fingers need the screen's size and turn, and Android didn't tell".into()),
        }
    }

    /// Where a pixel of the screen, as it is turned, lies on the touch screen.
    fn place(&self, x: f64, y: f64) -> (i64, i64) {
        let (w, h) = (self.width, self.height);
        let (x, y) = match self.turns {
            1 => (w - y, x),
            2 => (w - x, h - y),
            3 => (y, h - x),
            _ => (x, y),
        };
        let units = |at: f64, of: f64| (at / of * EDGE).round().clamp(0.0, EDGE) as i64;
        (units(x, w), units(y, h))
    }
}

/// What the touch screen reports when `cmd` moves two fingers.
pub fn fingers(cmd: &Value, upright: &Upright) -> Vec<String> {
    let mut out = Vec::new();
    let mut tell = |code: &str, value: i64| out.push(format!("EV_ABS:ABS_MT_{code}:{value}"));
    for (slot, x, y) in [(0, "x", "y"), (1, "x2", "y2")] {
        let at = cmd[x].as_f64().zip(cmd[y].as_f64());
        if cmd["phase"] == "up" {
            tell("SLOT", slot);
            tell("TRACKING_ID", -1);
        } else if let Some((x, y)) = at {
            let (x, y) = upright.place(x, y);
            tell("SLOT", slot);
            tell("TRACKING_ID", slot + 1);
            tell("POSITION_X", x);
            tell("POSITION_Y", y);
            tell("PRESSURE", 1024);
        }
    }
    out.push("EV_SYN:0:0".into());
    out
}

fn button(name: &str) -> Option<u32> {
    Some(match name {
        "home" => 3,
        "back" => 4,
        "recents" => 187,
        "lock" => 26,
        "volume_up" => 24,
        "volume_down" => 25,
        _ => return None,
    })
}

/// One word for the shell, whatever is in it.
pub fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// `input text` reads `%s` as a space, and has no way to say `%s` itself:
/// [`text`] never puts the two into one command.
fn escaped(text: &str) -> String {
    text.replace(' ', "%s")
}

/// Letters of a US keyboard's second layer: Alt and a key gives the accent of
/// the letter typed next, or a letter by itself. With the key, and the letters
/// in the order of their bases.
const ACCENTS: [(char, &str, &str); 5] = [
    ('e', "áéíóúýÁÉÍÓÚÝ", "aeiouyAEIOUY"),
    ('u', "äëïöüÿÄËÏÖÜ", "aeiouyAEIOU"),
    ('i', "âêîôûÂÊÎÔÛ", "aeiouAEIOU"),
    ('n', "ãñõÃÑÕ", "anoANO"),
    ('`', "àèìòùÀÈÌÒÙ", "aeiouAEIOU"),
];
const BACKQUOTE: u32 = 68;

/// The keys, pressed together or alone, that type a letter no key has.
fn accented(c: char) -> Option<Vec<Vec<u32>>> {
    match c {
        'ß' => return Some(vec![vec![ALT, key_code("s")?.0]]),
        'ç' => return Some(vec![vec![ALT, key_code("c")?.0]]),
        'Ç' => return Some(vec![vec![ALT, SHIFT, key_code("c")?.0]]),
        _ => {}
    }
    let (dead, base) = ACCENTS.iter().find_map(|(dead, letters, bases)| {
        let at = letters.chars().position(|letter| letter == c)?;
        Some((*dead, bases.chars().nth(at)?))
    })?;
    let dead = match dead {
        '`' => BACKQUOTE,
        key => key_code(&key.to_string())?.0,
    };
    let (key, shift) = key_code(&base.to_string())?;
    let letter = if shift { vec![SHIFT, key] } else { vec![key] };
    Some(vec![vec![ALT, dead], letter])
}

/// The commands that type `text`: Enter, Tab and accents as keys, the rest in
/// pieces.
pub fn text(text: &str) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let mut piece = String::new();
    let flush = |piece: &mut String, out: &mut Vec<Value>| {
        if !piece.is_empty() {
            out.push(json!({ "op": "text", "text": std::mem::take(piece) }));
        }
    };
    for (i, c) in text.chars().enumerate() {
        match c {
            '\n' | '\t' => {
                flush(&mut piece, &mut out);
                out.push(json!({ "op": "keys", "codes": [if c == '\n' { 66 } else { 61 }] }));
            }
            ' '..='~' => {
                if piece.len() >= TEXT_CHUNK || (c == 's' && piece.ends_with('%')) {
                    flush(&mut piece, &mut out);
                }
                piece.push(c);
            }
            _ => {
                let presses = accented(c).ok_or_else(|| {
                    format!(
                        "character {} is no letter, digit or sign that keys can type on Android; \
                         nothing was typed",
                        i + 1
                    )
                })?;
                flush(&mut piece, &mut out);
                out.push(json!({ "op": "letter", "presses": presses }));
            }
        }
    }
    flush(&mut piece, &mut out);
    Ok(out)
}

/// Whether a command of [`text`] presses keys together, which Android's `input`
/// can since version 12.
pub fn is_a_chord(cmd: &Value) -> bool {
    cmd["op"] == "letter"
}

/// The command for one key or a chord (`["cmd", "a"]`).
pub fn chord(keys: &[String]) -> Result<Value, String> {
    if keys.is_empty() {
        return Err("keys is empty".into());
    }
    let mut codes = Vec::new();
    for (i, name) in keys.iter().enumerate() {
        let (code, shift) =
            key_code(name).ok_or_else(|| format!("keys[{i}] is no key name, letter or digit"))?;
        if shift && !codes.contains(&SHIFT) {
            codes.push(SHIFT);
        }
        codes.push(code);
    }
    Ok(json!({ "op": "keys", "codes": codes }))
}

/// Android's code of a key, and whether it needs Shift. Android has no Command
/// key: what is Command on a Mac is Control there.
fn key_code(name: &str) -> Option<(u32, bool)> {
    let named = match name.to_ascii_lowercase().as_str() {
        "enter" | "return" => 66,
        "escape" | "esc" => 111,
        "backspace" => 67,
        "tab" => 61,
        "space" | " " => 62,
        "delete" => 112,
        "up" | "arrowup" => 19,
        "down" | "arrowdown" => 20,
        "left" | "arrowleft" => 21,
        "right" | "arrowright" => 22,
        "home" => 122,
        "end" => 123,
        "pageup" => 92,
        "pagedown" => 93,
        "cmd" | "command" | "meta" | "ctrl" | "control" => CTRL,
        "alt" | "option" => ALT,
        "shift" => SHIFT,
        _ => 0,
    };
    if named != 0 {
        return Some((named, false));
    }
    let mut chars = name.chars();
    let (c, None) = (chars.next()?, chars.next()) else {
        return None;
    };
    Some(match c {
        'a'..='z' => (29 + (c as u32 - 'a' as u32), false),
        'A'..='Z' => (29 + (c as u32 - 'A' as u32), true),
        '0'..='9' => (7 + (c as u32 - '0' as u32), false),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(cmds: &[Value]) -> Vec<String> {
        cmds.iter().map(|c| line(c).unwrap().unwrap()).collect()
    }

    #[test]
    fn a_touch_is_one_finger_at_a_whole_pixel() {
        let touch = json!({ "op": "touch", "phase": "down", "x": 10.6, "y": -3.0 });
        assert_eq!(
            line(&touch).unwrap().unwrap(),
            "input motionevent DOWN 11 0"
        );
        let two = json!({ "op": "touch", "phase": "down", "x": 1, "y": 1, "x2": 2, "y2": 2 });
        assert!(check(&two).is_ok());
        assert!(line(&json!({ "op": "touch", "phase": "hover" })).is_err());
    }

    /// Asked of an emulator with a screen of 1080x2400: it counted two fingers,
    /// at 216 and 864 across and 1200 down.
    #[test]
    fn two_fingers_are_what_the_touch_screen_reports() {
        let upright =
            Upright::read("Physical size: 1080x2400\nmCurrentRotation=ROTATION_0\n").unwrap();
        let two =
            json!({ "op": "touch", "phase": "move", "x": 216, "y": 1200, "x2": 864, "y2": 1200 });
        assert_eq!(
            fingers(&two, &upright).join(" "),
            "EV_ABS:ABS_MT_SLOT:0 EV_ABS:ABS_MT_TRACKING_ID:1 EV_ABS:ABS_MT_POSITION_X:6553 \
             EV_ABS:ABS_MT_POSITION_Y:16384 EV_ABS:ABS_MT_PRESSURE:1024 \
             EV_ABS:ABS_MT_SLOT:1 EV_ABS:ABS_MT_TRACKING_ID:2 EV_ABS:ABS_MT_POSITION_X:26214 \
             EV_ABS:ABS_MT_POSITION_Y:16384 EV_ABS:ABS_MT_PRESSURE:1024 EV_SYN:0:0"
        );
        let up = json!({ "op": "touch", "phase": "up", "x": 1, "y": 1 });
        assert_eq!(
            fingers(&up, &upright).join(" "),
            "EV_ABS:ABS_MT_SLOT:0 EV_ABS:ABS_MT_TRACKING_ID:-1 \
             EV_ABS:ABS_MT_SLOT:1 EV_ABS:ABS_MT_TRACKING_ID:-1 EV_SYN:0:0"
        );
    }

    #[test]
    fn a_turned_screen_has_its_corners_elsewhere() {
        let turned = |degrees: u16| {
            let size = "Physical size: 1440x3200\nOverride size: 1000x2000";
            Upright::read(&format!("{size}\nmCurrentRotation=ROTATION_{degrees}\n")).unwrap()
        };
        // The top left corner of what one sees.
        assert_eq!(turned(0).place(0.0, 0.0), (0, 0));
        assert_eq!(turned(90).place(0.0, 0.0), (32767, 0));
        assert_eq!(turned(180).place(0.0, 0.0), (32767, 32767));
        assert_eq!(turned(270).place(0.0, 0.0), (0, 32767));
        // Asked of an emulator: a finger at a quarter across and two fifths down
        // of its touch screen was here, by Android's own count.
        let turned = |degrees: u16| {
            let turn = format!("mCurrentRotation=ROTATION_{degrees}\n");
            Upright::read(&format!("Physical size: 1080x2400\n{turn}")).unwrap()
        };
        assert_eq!(turned(0).place(270.0, 960.0), (8192, 13107));
        assert_eq!(turned(90).place(960.0, 810.0), (8192, 13107));
        assert_eq!(turned(270).place(1440.0, 270.0), (8192, 13107));
        // Outside is the edge.
        assert_eq!(turned(0).place(-5.0, 9999.0), (0, 32767));
        assert!(Upright::read("Physical size: 1080x2400\n").is_err());
        assert!(Upright::read("mCurrentRotation=ROTATION_0\n").is_err());
    }

    #[test]
    fn a_button_is_pressed_once_however_it_is_held() {
        let press = |phase: &str| json!({ "op": "button", "button": "back", "phase": phase });
        assert_eq!(line(&press("down")).unwrap().unwrap(), "input keyevent 4");
        assert_eq!(line(&press("up")).unwrap(), None);
        assert!(line(&json!({ "op": "button", "button": "siri", "phase": "down" })).is_err());
    }

    #[test]
    fn text_is_one_word_for_the_shell() {
        assert_eq!(
            lines(&text("it's $HOME; `x`").unwrap()),
            [r"input text 'it'\''s%s$HOME;%s`x`'"]
        );
        assert_eq!(
            lines(&text("a\n\tb").unwrap()),
            [
                "input text 'a'",
                "input keyevent 66",
                "input keyevent 61",
                "input text 'b'"
            ]
        );
    }

    /// Every letter here was typed on an emulator with these keys, and read back.
    #[test]
    fn letters_with_an_accent_take_two_presses() {
        assert_eq!(
            lines(&text("grüßÉ!").unwrap()),
            [
                "input text 'gr'",
                "{ input keycombination 57 49 && input keyevent 49; }",
                "{ input keycombination 57 47; }",
                "{ input keycombination 57 33 && input keycombination 59 33; }",
                "input text '!'",
            ]
        );
        for (_, letters, bases) in ACCENTS {
            assert_eq!(letters.chars().count(), bases.chars().count());
            assert!(letters.chars().all(|c| accented(c).is_some()));
        }
        assert_eq!(
            lines(&text("çÇ").unwrap()),
            [
                "{ input keycombination 57 31; }",
                "{ input keycombination 57 59 31; }"
            ]
        );
    }

    #[test]
    fn a_percent_sign_before_an_s_stays_one() {
        assert_eq!(
            lines(&text("100%sure").unwrap()),
            ["input text '100%'", "input text 'sure'"]
        );
        assert_eq!(lines(&text("5% s").unwrap()), ["input text '5%%ss'"]);
    }

    #[test]
    fn a_long_text_comes_in_pieces_that_make_it_up() {
        let long = "abcdefghij".repeat(10);
        let cmds = text(&long).unwrap();
        assert_eq!(cmds.len(), 3);
        let whole: String = cmds.iter().map(|c| c["text"].as_str().unwrap()).collect();
        assert_eq!(whole, long);
    }

    #[test]
    fn what_can_t_be_typed_is_refused_before_anything_is() {
        let error = text("ol日").unwrap_err();
        assert!(
            error.contains("character 3") && !error.contains('日'),
            "{error}"
        );
        assert!(text("").unwrap().is_empty());
    }

    #[test]
    fn chords_are_pressed_together() {
        let keys = |keys: &[&str]| {
            let keys: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
            chord(&keys).map(|cmd| line(&cmd).unwrap().unwrap())
        };
        assert_eq!(keys(&["enter"]).unwrap(), "input keyevent 66");
        assert_eq!(keys(&["cmd", "a"]).unwrap(), "input keycombination 113 29");
        assert_eq!(keys(&["Z"]).unwrap(), "input keycombination 59 54");
        assert!(keys(&["cmd", "nokey"]).unwrap_err().contains("keys[1]"));
        assert!(keys(&[]).is_err());
    }
}
