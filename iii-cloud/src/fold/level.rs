//! The level a line writes itself where iii cloud reads none: it knows a level that is a word (`"level":"error"`,
//! `level=error`, `ERROR …` first or after one more word), and keeps every other line as `info`.

use serde_json::{Map, Value};

use super::entry::{Level, Line};

/// What a word says of a line, in any case: `SEVERE`, `crit`.
fn named(word: &str) -> Option<Level> {
    let word = word.trim().to_ascii_lowercase();
    let begins = |all: &[&str]| all.iter().any(|w| word.starts_with(w));
    if begins(&["err", "fatal", "crit", "alert", "emerg", "panic", "severe"]) {
        Some(Level::Error)
    } else if begins(&["warn"]) {
        Some(Level::Warn)
    } else if begins(&["debug", "trace", "verbose"]) {
        Some(Level::Debug)
    } else if begins(&["info", "notice"]) {
        Some(Level::Info)
    } else {
        None
    }
}

/// The level a line writes itself, when iii cloud read none.
pub fn own(line: &Line) -> Option<Level> {
    if line.level != Level::Info || line.raised {
        return None;
    }
    let text = line.text.lines().next().unwrap_or("");
    match text.starts_with('{') {
        true => of_json(serde_json::from_str::<Value>(text).ok()?.as_object()?),
        false => of_text(text),
    }
}

/// Of a JSON line. pino's and bunyan's are numbers (`50`), Monolog's too (`400`).
pub fn of_json(line: &Map<String, Value>) -> Option<Level> {
    const KEYS: [&str; 9] = [
        "level",
        "severity",
        "levelname",
        "level_name",
        "lvl",
        "loglevel",
        "log_level",
        "log.level",
        "@l",
    ];
    let own = KEYS.iter().filter_map(|k| line.get(*k));
    let inner = line.get("log").and_then(|log| log.get("level"));
    own.chain(inner).find_map(|v| match v {
        Value::String(s) => named(s),
        other => match other.as_u64()? {
            10..=29 | 100..=199 => Some(Level::Debug),
            30..=39 | 200..=299 => Some(Level::Info),
            40..=49 | 300..=399 => Some(Level::Warn),
            50..=60 | 400..=600 => Some(Level::Error),
            _ => None,
        },
    })
}

/// Of a line of text, after its date and time: `2026-12-23 10:05:03,123 ERROR shop …` as Python and log4j write
/// it, `2026/12/23 10:05:03 [error] …` as nginx does. Between them may stand a thread in brackets and one name.
pub fn of_text(line: &str) -> Option<Level> {
    let mut rest = line.trim_start();
    if !rest.starts_with(|c: char| c.is_ascii_digit() || c == '[') {
        return None;
    }
    let (mut timed, mut names) = (false, 0);
    for _ in 0..8 {
        rest = rest.trim_start_matches([' ', '-', '|']);
        if let Some(inner) = rest.strip_prefix('[') {
            let (inner, after) = inner.split_once(']').filter(|(i, _)| i.len() < 64)?;
            // Apache's `[core:error]`.
            let word = inner.rsplit(':').next().unwrap_or(inner);
            if timed
                && word.bytes().all(|c| c.is_ascii_alphabetic())
                && let Some(level) = exact(&word.to_ascii_uppercase())
            {
                return Some(level);
            }
            timed |= inner.contains(':') && inner.bytes().any(|c| c.is_ascii_digit());
            rest = after;
            continue;
        }
        let end = rest.find([' ', '[', '|']).unwrap_or(rest.len());
        let (word, after) = rest.split_at(end);
        let b = word.as_bytes();
        let time = b.first().is_some_and(u8::is_ascii_digit)
            && b.iter().any(|c| b":-/".contains(c))
            && b.iter()
                .all(|c| c.is_ascii_digit() || b":-/.,+TZ".contains(c));
        if time {
            timed = true;
        } else if let Some(level) = exact(word.trim_end_matches(':')).filter(|_| timed) {
            return Some(level);
        } else if !matches!(word, "UTC" | "GMT") {
            names += 1;
            if !timed || names > 1 || word.is_empty() {
                return None;
            }
        }
        rest = after;
    }
    None
}

fn exact(word: &str) -> Option<Level> {
    const WORDS: [&str; 16] = [
        "ALERT", "CRIT", "CRITICAL", "DEBUG", "EMERG", "ERR", "ERROR", "FATAL", "INFO", "NOTICE",
        "PANIC", "SEVERE", "TRACE", "VERBOSE", "WARN", "WARNING",
    ];
    WORDS.contains(&word).then(|| named(word)).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_iii_cloud_does_not_read_is_read_here() {
        for (line, want) in [
            (
                r#"{"level":50,"time":1,"msg":"no van"}"#,
                Some(Level::Error),
            ),
            (r#"{"level":60,"msg":"no van"}"#, Some(Level::Error)),
            (r#"{"level":40,"msg":"late"}"#, Some(Level::Warn)),
            (r#"{"level":30,"msg":"ready"}"#, Some(Level::Info)),
            (r#"{"level":20,"msg":"ready"}"#, Some(Level::Debug)),
            (
                r#"{"message":"no van","level":400,"level_name":"ERROR"}"#,
                Some(Level::Error),
            ),
            (
                r#"{"levelname":"ERROR","message":"no van"}"#,
                Some(Level::Error),
            ),
            (
                r#"{"log.level":"error","message":"no van"}"#,
                Some(Level::Error),
            ),
            (
                r#"{"log":{"level":"warn"},"message":"late"}"#,
                Some(Level::Warn),
            ),
            (r#"{"@l":"Error","@m":"no van"}"#, Some(Level::Error)),
            (r#"{"level":"gold","msg":"ready"}"#, None),
            (r#"{"level":3,"msg":"ready"}"#, None),
            (r#"{"msg":"ready"}"#, None),
        ] {
            let Value::Object(map) = serde_json::from_str(line).unwrap() else {
                panic!("{line}");
            };
            assert_eq!(of_json(&map), want, "{line}");
        }
        for (line, want) in [
            (
                "2026-12-23 10:05:03,123 ERROR shop no van",
                Some(Level::Error),
            ),
            (
                "2026-12-23 10:05:03,123 [main] WARN  com.acme.Shop - late",
                Some(Level::Warn),
            ),
            (
                "2026-12-23 10:05:03,123 - shop.orders - ERROR - no van",
                Some(Level::Error),
            ),
            (
                "2026-12-23 10:05:03,123 shop.orders CRITICAL no van",
                Some(Level::Error),
            ),
            (
                "2026/12/23 10:05:03 [error] 31#31: *1 connect() failed",
                Some(Level::Error),
            ),
            (
                "[Wed Dec 23 10:05:03.123 2026] [core:error] [pid 57] no van",
                Some(Level::Error),
            ),
            (
                "2026-12-23 10:05:03.123 UTC [57] FATAL:  no such database",
                Some(Level::Error),
            ),
            (
                "2026-12-23 10:05:03 INFO retry after ERROR 57",
                Some(Level::Info),
            ),
            ("2026-12-23 10:05:03 van 57 had an ERROR", None),
            ("2026-12-23 10:05:03 Error page shown", None),
            ("10:05 ERRORS: 0", None),
            ("57 ERROR", None),
            ("Order 57 ERROR", None),
            ("[van 57] ERROR", None),
            ("", None),
            ("[", None),
        ] {
            assert_eq!(of_text(line), want, "{line}");
        }
    }
}
