//! A program that stops writes why without a level word (`TypeError: …`, `thread 'main' panicked at
//! …`, `Killed`), and iii cloud keeps such a line as `info`. Here it is told as the error it is, and
//! only when the line itself is a crash: `retrying after TypeError: …` is what the program said.

use std::collections::HashMap;

use super::entry::{GAP, Level, Line, exceptional, inner};

/// What a window is searched for: iii cloud looks for one text at a time, in the case it is written, and goes through
/// every line for it. The first `ASKED` are as few as find what a program writes while it goes on. The others mostly
/// end one: they are read where a worker left, and searched for only before a version, once they were found since.
pub const WORDS: [&str; 8] = [
    "Error",
    "Exception",
    "panic",
    "Killed",
    "egmentation fault",
    "FATAL",
    "nhandled",
    "Traceback",
];
pub const ASKED: usize = 3;

/// A search for the first words finds this line.
pub fn asked_for(text: &str) -> bool {
    word(text).is_some_and(|w| WORDS[..ASKED].contains(&w))
}

/// Bytes of a message's first line looked at.
const LOOKED: usize = 1_000;

fn first(text: &str) -> &str {
    let text = text.trim_start_matches(['\n', '\r']);
    let text = &text[..text.floor_char_boundary(LOOKED)];
    text.lines().next().unwrap_or("")
}

/// The line is a crash that says no level.
pub fn crashed(text: &str) -> bool {
    is(first(text))
}

/// The word a crash, or the cause of one, is found by: the first of `WORDS` in it.
pub fn word(text: &str) -> Option<&'static str> {
    let line = first(text);
    let found = WORDS.into_iter().find(|w| line.contains(w))?;
    (caused(line) || is(line)).then_some(found)
}

/// The word that a crash was found by, from what its lines say together: a panic's reason may name an error, and a
/// trace is found by its first line where its reason has none of the words.
pub fn found_by(said: &str, body: &[String]) -> Option<&'static str> {
    if panics(said) {
        return Some("panic");
    }
    word(said).or_else(|| word(body.first()?))
}

/// The name of an exception and what it says, with no trace in the same message: `KeyError: 'weight'`.
pub fn alone(text: &str) -> bool {
    let line = first(text);
    !caused(line) && exceptional(said(line)) && text.trim().len() == line.trim().len()
}

/// `Caused by: java.net.ConnectException: Connection refused`: iii cloud keeps it as a line of its own.
fn caused(line: &str) -> bool {
    line.starts_with("Caused by: ")
}

/// A Java trace that says no cause in its own lines: one may come in the line after.
pub fn may_have_a_cause(text: &str) -> bool {
    const PLACES: [&str; 6] = [
        ".java:",
        ".kt:",
        ".scala:",
        ".groovy:",
        "(Native Method)",
        "(Unknown Source)",
    ];
    let mut lines = text.lines().skip(1);
    let framed = |l: &str| l.starts_with("at ") && PLACES.iter().any(|p| l.contains(p));
    lines.clone().any(|l| framed(l.trim_start()))
        && !lines.any(|l| caused(l.trim_start()))
        && !caused(first(text))
}

/// What follows a name is what was counted of it, or whether there is any: `MeanAbsoluteError: 0.12`,
/// `Unhandled errors: 0`, `panic: false`.
fn counted(after: &str) -> bool {
    let after = after.trim_start_matches([':', '=', ' ']).trim_end();
    let value = |text: &str| {
        let word = text.split_once(' ').map_or(text, |(word, _)| word);
        let number = word.bytes().any(|c| c.is_ascii_digit())
            && word
                .bytes()
                .all(|c| c.is_ascii_digit() || b".,-+e%".contains(&c));
        let told = matches!(word, "false" | "true" | "none" | "None" | "null" | "nil");
        (number || told).then_some(word.len())
    };
    let Some(end) = value(after) else {
        return false;
    };
    // `FATAL: 0 ERROR: 0 WARN: 3`, `ValidationError: 0 today, NetworkError: 2 today`.
    let more = after[end..].trim_start();
    more.is_empty()
        || more
            .split_once(": ")
            .is_some_and(|(_, n)| value(n).is_some())
}

/// A line without the time, the tags and the colors before what it says.
fn said(line: &str) -> &str {
    let mut rest = line.trim();
    for _ in 0..6 {
        let after = if let Some(color) = rest.strip_prefix("\u{1b}[") {
            color.find('m').filter(|n| *n < 12).map(|n| &color[n + 1..])
        } else if rest.starts_with("[Unhandled") {
            None
        } else if rest.starts_with('[') {
            rest.find(']').filter(|n| *n < 64).map(|n| &rest[n + 1..])
        } else if let Some(process) = rest.strip_prefix("(node:") {
            process.find(')').map(|n| &process[n + 1..])
        } else {
            rest.split_once(' ').and_then(|(token, after)| {
                let b = token.as_bytes();
                let time = b[..b.len().min(1)].iter().all(u8::is_ascii_digit)
                    && b.iter().any(|c| b":-/".contains(c))
                    && b.iter()
                        .all(|c| c.is_ascii_digit() || b":-/.,+TZ".contains(c));
                (time || matches!(token, "UTC" | "GMT" | "")).then_some(after)
            })
        };
        match after {
            Some(after) => rest = after.trim_start(),
            None => break,
        }
    }
    rest
}

/// The line is what a program, or what runs it, writes of its end.
fn is(line: &str) -> bool {
    const BEGINS: [&str; 13] = [
        "** (",
        "Exception in thread ",
        "Killed by signal ",
        "Killed process ",
        "Out of memory: Killed process ",
        "PHP Fatal error",
        "Segmentation fault",
        "Uncaught Exception",
        "http: panic serving ",
        "panic: ",
        "panicked at ",
        "segmentation fault",
        "uncaughtException",
    ];
    let said = said(line);
    if said.strip_prefix("panic: ").is_some_and(counted) {
        return false;
    }
    if said == "Killed"
        || BEGINS.iter().any(|b| said.starts_with(b))
        || waits(said).is_some()
        || panics(said)
    {
        return true;
    }
    let what = said.trim_start_matches('[').trim_start_matches(['U', 'u']);
    if let Some(what) = what.strip_prefix("nhandled") {
        let what = what.trim_start().to_ascii_lowercase();
        let after = what.split_once(':').map_or("", |(_, after)| after);
        return !counted(after)
            && ["error", "exception", "promise", "rejection"]
                .iter()
                .any(|w| what.starts_with(w));
    }
    if let Some(after) = said.strip_prefix("FATAL") {
        return !after.starts_with(|c: char| c.is_alphanumeric() || c == '_') && !counted(after);
    }
    let names = |name: &str| name.ends_with("Error") || name.ends_with("Exception");
    // Ruby's: `/app/a.rb:3:in 'pack': no weight (RuntimeError)`.
    if said.contains(":in ")
        && let Some((_, name)) = said.strip_suffix(')').and_then(|s| s.rsplit_once(" ("))
    {
        return names(name);
    }
    // What a shell says of a program: `./run.sh: line 3:    57 Killed      node app.js`.
    if let Some((shell, after)) = said.split_once(": line ") {
        let number = |text: &str| {
            let after = text.trim_start_matches(|c: char| c.is_ascii_digit());
            (after.len() < text.len()).then(|| after.to_string())
        };
        let ended = number(after)
            .and_then(|a| number(a.strip_prefix(':')?.trim_start()))
            .is_some_and(|a| {
                let how = a.trim_start();
                how.starts_with("Killed") || how.starts_with("Segmentation fault")
            });
        return ended && !shell.contains(' ') && (shell.contains('/') || shell.ends_with("sh"));
    }
    let name = said.strip_prefix("Uncaught ").unwrap_or(said);
    let end = name
        .bytes()
        .take_while(|c| c.is_ascii_alphanumeric() || b"_.$:".contains(c))
        .count();
    let (name, after) = (name[..end].trim_end_matches(':'), &name[end..]);
    // A key that isn't there may be a number.
    exceptional(said) && names(name) && (name.ends_with("KeyError") || !counted(after))
}

/// `thread 'main' panicked at src/main.rs:57:5:`
fn panics(bare: &str) -> bool {
    bare.starts_with("thread '") && bare.contains("panicked at ")
}

/// Which line says why, of a crash that says it on one of its own.
#[derive(Clone, Copy, PartialEq)]
enum Why {
    /// The very next one: `thread 'main' panicked at src/main.rs:57:5:`.
    Next,
    /// The next that names an exception: `Traceback (most recent call last):`.
    Exception,
}

fn waits(bare: &str) -> Option<Why> {
    let inner = inner(bare);
    if inner.starts_with("Traceback (most recent call last)")
        || inner.starts_with("Exception Group Traceback (most recent call last)")
    {
        Some(Why::Exception)
    } else if panics(bare) && bare.ends_with(':') {
        Some(Why::Next)
    } else {
        None
    }
}

/// What the lines after `text` must still say. A message of several lines may say it all.
fn unsaid(text: &str) -> Option<Why> {
    let why = waits(first(text).trim())?;
    let mut rest = text.lines().filter(|l| !l.trim().is_empty()).skip(1);
    let told = match why {
        Why::Next => rest.next().is_some(),
        Why::Exception => rest.any(reason),
    };
    (!told).then_some(why)
}

/// `KeyError: 'weight'`, not a line of the code in a trace.
fn reason(line: &str) -> bool {
    !line.starts_with([' ', '\t']) && exceptional(line.trim())
}

/// Which lines are among those given.
#[derive(Clone, Copy, PartialEq)]
pub enum Among {
    /// Every one that was written.
    All,
    /// Only the crashes: the very next line isn't known.
    Crashes,
    /// Those a person's search found: none goes on with another.
    Found,
}

/// Makes errors of the lines of a crash that iii cloud gave no level, and of the line that says why.
/// `lines` come oldest first. Tells the lines whose reason isn't among them.
pub fn raise(lines: &mut [Line], among: Among) -> Vec<usize> {
    // The stream of `entry`: copies of a worker, about one request.
    let stream = |l: &Line| {
        [
            Some(l.source.clone()),
            l.worker.clone(),
            l.group.clone(),
            l.deployment.clone(),
            l.trace.clone(),
        ]
    };
    let mut open: HashMap<[Option<String>; 5], (usize, Why)> = HashMap::new();
    let mut without = Vec::new();
    for at in 0..lines.len() {
        let line = &lines[at];
        let quiet = line.level < Level::Warn || line.raised;
        let bare = first(&line.text).trim();
        let crash = quiet && crashed(&line.text);
        let caused = quiet && among != Among::Found && caused(bare);
        let mut raised = crash || caused;
        if !open.is_empty() && !bare.is_empty() {
            let stream = stream(line);
            if let Some((crashed, why)) = open.get(&stream).copied() {
                let near = line.at.saturating_sub(lines[crashed].at) <= GAP;
                let opens = waits(bare).is_some() || panics(bare);
                let says = near
                    && line.level != Level::Warn
                    && match why {
                        Why::Next => !opens,
                        Why::Exception => reason(first(&line.text)),
                    };
                raised |= says && quiet;
                if says || opens || !near || why == Why::Next {
                    open.remove(&stream);
                }
                if !says && (opens || !near || why == Why::Next) {
                    without.push(crashed);
                }
            }
        }
        if crash
            && among != Among::Found
            && let Some(why) = unsaid(&line.text)
        {
            if among == Among::Crashes && why == Why::Next {
                without.push(at);
            } else {
                open.insert(stream(line), (at, why));
            }
        }
        if raised {
            lines[at].level = Level::Error;
            lines[at].raised = true;
        }
    }
    without.extend(open.into_values().map(|(at, _)| at));
    without.sort_unstable();
    without
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(at: i64, level: Level, text: &str) -> Line {
        Line {
            at,
            source: "worker".into(),
            worker: Some("courier".into()),
            group: None,
            deployment: None,
            level,
            raised: false,
            text: text.into(),
            trace: None,
        }
    }

    #[test]
    fn a_line_that_is_a_crash_is_known_and_one_that_speaks_of_one_is_not() {
        for text in [
            "TypeError: Cannot read properties of undefined (reading 'weight')\n    at pack (/app/a.js:3:5)",
            "TypeError [ERR_INVALID_ARG_TYPE]: The \"path\" argument must be of type string",
            "Uncaught TypeError: no weight",
            "java.lang.IllegalStateException: no label",
            "java.lang.NullPointerException",
            "Exception in thread \"main\" java.lang.OutOfMemoryError: Java heap space",
            "Unhandled exception. System.InvalidOperationException: no label",
            "Unhandled Promise Rejection: no van",
            "(node:57) UnhandledPromiseRejectionWarning: no van",
            "[UnhandledPromiseRejection: This error originated either by throwing inside] {\n  code: 'X'\n}",
            "Traceback (most recent call last):\n  File \"/a.py\", line 3, in run",
            "thread 'main' panicked at src/main.rs:57:5:",
            "thread 'tokio-runtime-worker' (57) panicked at src/main.rs:57:5:",
            "2026/12/23 10:00:00 http: panic serving 10.0.0.1:57: runtime error: invalid memory address",
            "2026-12-23 10:00:00.123 UTC [57] FATAL:  no such database",
            "[23-Dec-2026 10:00:00 UTC] PHP Fatal error:  Uncaught TypeError: no weight",
            "\u{1b}[31mTypeError: no weight\u{1b}[0m",
            "[courier] RangeError: no van",
            "Killed",
            "./run.sh: line 3:    57 Killed                  node app.js",
            "./run.sh: line 3:    57 Segmentation fault      (core dumped) node app.js",
            "Segmentation fault (core dumped)",
            "unhandledRejection TypeError: no weight",
            "unhandled exception: no van",
            "** (RuntimeError) no weight",
            "/app/a.rb:3:in 'pack': no weight (RuntimeError)",
            "Shop::PackError: no weight",
        ] {
            assert!(crashed(text), "{text}");
            assert!(word(text).is_none_or(|w| text.contains(w)), "{text}");
        }
        for text in [
            "",
            "Order 57 accepted",
            "retrying after TypeError: no weight",
            "Van 57 answered with java.io.IOException: closed",
            "Error rate: 0",
            "Killed 3 stale jobs",
            "Unhandled webhook event order.packed",
            "(node:57) [DEP0018] DeprecationWarning: Unhandled promise rejections are deprecated",
            "2026-12-23 10:00:00 INFO retry after TypeError: no weight",
            "FATALITY is a game",
            "don't panic: the van is near",
            "panic button pressed",
            "Exception list loaded",
            "OrderService: started",
            "DeprecationWarning: Buffer() is deprecated",
            "ErrorBoundary: mounted",
            "Rules: line 3: 57 Killed",
            "{\"level\":\"info\",\"msg\":\"TypeError: no weight\"}",
            "level=info msg=\"TypeError: no weight\"",
            "Default TypeError: ",
            "MeanAbsoluteError: 0.12",
            "ValidationError: 0 today, NetworkError: 2 today",
            "ValidationError: 0",
            "Unhandled errors: 0",
            "panic: false",
            "FATAL: 0 ERROR: 0 WARN: 3",
            "TypeError: none",
        ] {
            assert!(!crashed(text), "{text}");
            assert_eq!(word(text), None, "{text}");
        }
        for (text, want) in [
            ("KeyError: 57", Some("Error")),
            ("ValueError: 57 is no weight", Some("Error")),
            ("Shop::PackError: no weight", Some("Error")),
            ("java.io.IOException: closed", Some("Exception")),
            ("thread 'main' panicked at a.rs:1:1:", Some("panic")),
            (
                "Caused by: java.io.IOException: disk full",
                Some("Exception"),
            ),
            ("Caused by: shop.NoLabel: no van", None),
            ("Killed", Some("Killed")),
            (
                "Unhandled exception. System.IO.IOException: x",
                Some("Exception"),
            ),
            ("Traceback (most recent call last):", Some("Traceback")),
            ("** (exit) no van", None),
        ] {
            assert_eq!(word(text), want, "{text}");
        }
    }

    #[test]
    fn the_line_that_says_why_is_raised_with_the_crash_and_no_other() {
        use Level::{Error, Info, Warn};
        let ms = 1_000_000;
        let read = |all: &[(i64, Level, &str)], among: Among| {
            let mut lines: Vec<Line> = all.iter().map(|(at, l, t)| line(at * ms, *l, t)).collect();
            let left = raise(&mut lines, among);
            let raised: Vec<usize> = (0..lines.len()).filter(|n| lines[*n].raised).collect();
            assert!(raised.iter().all(|n| lines[*n].level == Error));
            // Once more changes nothing.
            assert_eq!(raise(&mut lines, among), left);
            assert_eq!(
                (0..lines.len()).filter(|n| lines[*n].raised).count(),
                raised.len()
            );
            (raised, left)
        };
        let panicked = "thread 'main' panicked at src/main.rs:57:5:";
        let traced = "Traceback (most recent call last):\n  File \"/a.py\", line 3, in run";
        for (what, all, among, want) in [
            (
                "a panic and the very next line",
                vec![
                    (0, Info, panicked),
                    (1, Info, "no van"),
                    (2, Info, "Order 57 accepted"),
                ],
                Among::All,
                (vec![0, 1], vec![]),
            ),
            (
                "an exception after other lines",
                vec![
                    (0, Info, traced),
                    (1, Info, "Order 57 accepted"),
                    (2, Info, "shop.exceptions.NotFound: no van"),
                    (3, Info, "shop.exceptions.NotFound: no van"),
                ],
                Among::All,
                (vec![0, 2], vec![]),
            ),
            (
                "all in one message",
                vec![
                    (
                        0,
                        Info,
                        "thread 'main' panicked at src/main.rs:57:5:\nno van",
                    ),
                    (1, Info, "Order 57 accepted"),
                ],
                Among::All,
                (vec![0], vec![]),
            ),
            (
                "too late, or never",
                vec![
                    (0, Info, panicked),
                    (3_000, Info, "no van"),
                    (3_001, Info, traced),
                ],
                Among::All,
                (vec![0, 2], vec![0, 2]),
            ),
            (
                "another line came between",
                vec![
                    (0, Info, panicked),
                    (1, Warn, "Van is late"),
                    (2, Info, "no van"),
                ],
                Among::All,
                (vec![0], vec![0]),
            ),
            (
                "a panic after a panic",
                vec![
                    (0, Info, panicked),
                    (1, Info, panicked),
                    (2, Info, "no van"),
                ],
                Among::All,
                (vec![0, 1, 2], vec![0]),
            ),
            (
                "found by a search",
                vec![(0, Info, panicked), (1, Info, "no van")],
                Among::Found,
                (vec![0], vec![]),
            ),
            (
                "the crashes alone",
                vec![
                    (0, Info, panicked),
                    (1, Info, "TypeError: no van"),
                    (2, Info, traced),
                    (3, Info, "KeyError: 'van'"),
                ],
                Among::Crashes,
                (vec![0, 1, 2, 3], vec![0]),
            ),
            (
                "a reason that has a level",
                vec![
                    (0, Info, traced),
                    (1, Error, "Error: no van"),
                    (2, Info, "Van 57 is late"),
                ],
                Among::All,
                (vec![0], vec![]),
            ),
            (
                "with a level of its own",
                vec![(0, Error, panicked), (1, Info, "Order 57 accepted")],
                Among::All,
                (vec![], vec![]),
            ),
        ] {
            assert_eq!(read(&all, among), want, "{what}");
        }
        // Another worker's line is no reason of this one's.
        let mut lines = [line(0, Info, panicked), line(1, Info, "no van")];
        lines[1].worker = Some("shop".into());
        assert_eq!(raise(&mut lines, Among::All), [0]);
        assert_eq!(lines[1].level, Info);
    }

    /// One failure is one entry, whether iii cloud gave its lines a level or not.
    #[test]
    fn a_crash_goes_on_as_it_does_when_its_lines_have_a_level() {
        for all in [
            [
                "Traceback (most recent call last):\n  File \"/a.py\", line 3, in run",
                "ValueError: no van",
                "During handling of the above exception, another exception occurred:",
                "Traceback (most recent call last):\n  File \"/a.py\", line 5, in run",
                "KeyError: 'van'",
            ]
            .as_slice(),
            &[
                "/app/a.js:57\n    load();\n    ^",
                "TypeError: no van\n    at load (/app/a.js:57:5)",
            ],
            &["thread 'main' panicked at src/main.rs:57:5:", "no van"],
        ] {
            let mut lines: Vec<Line> = (0..)
                .zip(all)
                .map(|(n, t)| line(n, Level::Info, t))
                .collect();
            let plain = super::super::entry::entries(&lines, false);
            assert_eq!(raise(&mut lines, Among::All), [0; 0]);
            let raised = super::super::entry::entries(&lines, false);
            assert_eq!((plain.len(), raised.len()), (1, 1), "{all:?}");
            assert_eq!(raised[0].sentence.template, plain[0].sentence.template);
            assert_eq!(
                (raised[0].level, &raised[0].body),
                (Level::Error, &plain[0].body)
            );
        }
    }
}
