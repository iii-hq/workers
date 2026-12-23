//! Lines into entries: what a program wrote as several lines (a stack trace, a panic, a printed
//! object) is one entry, whose sentence is what went wrong and whose body is the rest.

use std::collections::HashMap;

use super::head::head;
use super::sentence::{Sentence, sentence};

/// Two lines of one entry are at most this far apart.
const GAP: i64 = 2_000_000_000;
/// Lines of a body kept to be shown.
const BODY: usize = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
        }
    }

    pub fn read(text: &str) -> Self {
        match text {
            "debug" | "trace" => Level::Debug,
            "warn" | "warning" => Level::Warn,
            "error" | "fatal" => Level::Error,
            _ => Level::Info,
        }
    }
}

/// One line as iii cloud keeps it.
#[derive(Clone, Debug)]
pub struct Line {
    /// Nanoseconds since 1970.
    pub at: i64,
    pub source: String,
    pub worker: Option<String>,
    /// Which copy of the worker wrote it.
    pub group: Option<String>,
    pub deployment: Option<String>,
    pub level: Level,
    pub text: String,
    pub trace: Option<String>,
}

pub struct Entry {
    /// The line that carries the sentence, by its place among the lines given.
    pub line: usize,
    pub level: Level,
    pub sentence: Sentence,
    /// The sentence's own text, as it was written.
    pub text: String,
    pub body: Vec<String>,
}

/// What the lines after this one may still be.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// A sentence of its own: only a frame goes on with it.
    Plain,
    /// Inside a trace: frames, indented lines and closing brackets go on with it.
    Trace,
    /// A printed object is open: what is indented goes on with it.
    Object,
    /// The sentence is still to come: after `Traceback …`, `thread 'main' panicked at …:`.
    Waiting,
    /// The engine's last words before the reason (`<--- Last few GCs --->`).
    LastWords,
    /// Goroutines: `main.main()` is a frame, though it isn't indented.
    Goroutines,
}

struct Open {
    entry: usize,
    mode: Mode,
    at: i64,
}

/// The lines as entries, each stream (a copy of a worker) read by itself. `lines` come oldest
/// first. Frames whose sentence isn't among the lines make no entry, unless `loose`: the lines are
/// what a search found, so each stands for itself.
pub fn entries(lines: &[Line], loose: bool) -> Vec<Entry> {
    let mut entries: Vec<Option<Entry>> = Vec::with_capacity(lines.len());
    let mut open: HashMap<[&str; 4], Open> = HashMap::new();
    for (index, line) in lines.iter().enumerate() {
        let stream = [
            line.source.as_str(),
            line.worker.as_deref().unwrap_or(""),
            line.group.as_deref().unwrap_or(""),
            line.deployment.as_deref().unwrap_or(""),
        ];
        let state = open.entry(stream).or_insert(Open {
            entry: usize::MAX,
            mode: Mode::Plain,
            at: i64::MIN,
        });
        if line.at.saturating_sub(state.at) > GAP {
            settle(&mut entries, state);
            state.entry = usize::MAX;
            state.mode = Mode::Plain;
        }
        state.at = line.at;
        let said = head(&line.text);
        let mut first = true;
        for physical in said.text.lines() {
            feed(&mut entries, state, line, index, physical, first, loose);
            first &= physical.trim().is_empty();
        }
        if let Some(stack) = said.stack
            && let Some(Some(entry)) = entries.get_mut(state.entry)
        {
            entry
                .body
                .extend(stack.lines().skip(1).take(BODY).map(tidy));
            state.mode = Mode::Trace;
        }
    }
    for state in open.values() {
        settle(&mut entries, state);
    }
    entries.into_iter().flatten().collect()
}

/// An entry whose sentence never came says its first line.
fn settle(entries: &mut [Option<Entry>], state: &Open) {
    if matches!(state.mode, Mode::Waiting | Mode::LastWords)
        && let Some(Some(entry)) = entries.get_mut(state.entry)
        && entry.sentence.template.is_empty()
        && !entry.body.is_empty()
    {
        entry.text = entry.body.remove(0);
        entry.sentence = sentence(&entry.text);
    }
}

fn feed(
    entries: &mut Vec<Option<Entry>>,
    state: &mut Open,
    line: &Line,
    index: usize,
    text: &str,
    first: bool,
    loose: bool,
) {
    let bare = text.trim();
    if bare.is_empty() {
        return;
    }
    let shape = shape(text, bare, state.mode);
    let known = state.entry < entries.len();
    let goes_on = known
        && match shape {
            Shape::Frame | Shape::Closer => true,
            Shape::Indented => state.mode != Mode::Plain,
            Shape::Goroutine => true,
            Shape::Chained => state.mode == Mode::Trace,
            Shape::Opens => state.mode == Mode::Waiting,
            Shape::Panics | Shape::LastWords => false,
            Shape::Plain => matches!(state.mode, Mode::Waiting | Mode::LastWords) || !first,
        };
    if goes_on {
        let Some(entry) = entries[state.entry].as_mut() else {
            // The frames of a sentence before the first line.
            return;
        };
        entry.level = entry.level.max(line.level);
        let reason = match state.mode {
            Mode::Waiting => shape == Shape::Plain,
            Mode::LastWords => shape == Shape::Plain && bare.starts_with("FATAL ERROR"),
            _ => false,
        };
        if reason {
            let text = match entry.text.is_empty() {
                true => bare.to_string(),
                // `thread 'main' panicked at src/main.rs:57:5:`, then why.
                false => format!("{} {bare}", entry.text),
            };
            entry.line = index;
            entry.sentence = sentence(&text);
            entry.text = tidy(&text);
            state.mode = Mode::Trace;
            return;
        }
        state.mode = match shape {
            Shape::Goroutine => Mode::Goroutines,
            Shape::Chained => {
                // Another trace follows: its last line is what was raised in the end.
                let said = std::mem::take(&mut entry.text);
                entry.body.push(said);
                entry.sentence = Sentence::default();
                Mode::Waiting
            }
            Shape::Frame if state.mode == Mode::Plain => Mode::Trace,
            Shape::Closer if state.mode == Mode::Object => Mode::Plain,
            _ => state.mode,
        };
        if entry.body.len() < BODY {
            entry.body.push(tidy(text));
        }
        return;
    }
    settle(entries, state);
    state.entry = entries.len();
    if matches!(shape, Shape::Frame | Shape::Closer | Shape::Goroutine) && !loose {
        entries.push(None);
        state.mode = Mode::Trace;
        return;
    }
    let mut entry = Entry {
        line: index,
        level: line.level,
        sentence: Sentence::default(),
        text: String::new(),
        body: Vec::new(),
    };
    state.mode = match shape {
        Shape::Opens => Mode::Waiting,
        Shape::LastWords => Mode::LastWords,
        Shape::Panics if bare.ends_with(':') => Mode::Waiting,
        Shape::Panics => Mode::Trace,
        _ if bare.ends_with(['{', '[', '(']) => Mode::Object,
        _ if failure(bare) => Mode::Trace,
        _ => Mode::Plain,
    };
    if matches!(shape, Shape::Opens | Shape::LastWords) {
        entry.body.push(tidy(text));
    } else {
        entry.text = tidy(text);
        // A panic's reason is on its next line: read together.
        if state.mode != Mode::Waiting {
            entry.sentence = sentence(text);
        }
    }
    entries.push(Some(entry));
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Plain,
    Indented,
    Frame,
    /// `}` of a printed object.
    Closer,
    /// `goroutine 1 [running]:`.
    Goroutine,
    /// `Traceback (most recent call last):`, `/app/x.js:57`: what went wrong comes later.
    Opens,
    /// `thread 'main' panicked at …`.
    Panics,
    LastWords,
    /// `During handling of the above exception, another exception occurred:`.
    Chained,
}

fn shape(text: &str, bare: &str, mode: Mode) -> Shape {
    let b = bare.as_bytes();
    let indented = text.starts_with([' ', '\t']);
    let failing = mode != Mode::Plain;
    // The cheap question first: most lines begin with a letter that begins none of these.
    let special = match b[0] {
        b'a' => {
            indented && (bare.starts_with("at ") || bare.starts_with("async "))
                || bare.starts_with("at async ")
        }
        b'F' => bare.starts_with("File \"") && indented,
        b'f' => bare.starts_with("from ") && indented && bare.contains(':'),
        b'#' => {
            // PHP's and gdb's `#0 /app/x.php(57): …`; `#57 is ready` is a sentence.
            let digits = b[1..].iter().take_while(|c| c.is_ascii_digit()).count();
            digits > 0 && failing && b.get(1 + digits) == Some(&b' ')
        }
        b'.' => bare.starts_with("... ") && failing,
        b'^' | b'~' => b.iter().all(|c| matches!(c, b'^' | b'~' | b' ')),
        b'0'..=b'9' => {
            // Rust's and V8's `12: std::…`.
            let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
            digits <= 3
                && bare[digits..].starts_with(": ")
                && (indented && failing || bare[digits + 2..].starts_with("0x"))
        }
        b'n' => bare.starts_with("note: ") && failing,
        b's' => bare == "stack backtrace:",
        b'S' => bare == "Stack trace:" || bare.starts_with("Suppressed: ") && failing,
        b'C' => bare.starts_with("Caused by:"),
        b'c' => bare.starts_with("created by ") && failing,
        b'e' => bare.starts_with("exit status ") && mode == Mode::Goroutines,
        b'N' => bare.starts_with("Node.js v") && failing,
        b'[' => bare.starts_with("[signal ") && failing || bare.starts_with("[cause]:") && indented,
        b'<' => bare.starts_with("<--- JS stacktrace"),
        b'-' => {
            bare.starts_with("----- ") && failing || bare.starts_with("--> ") && indented && failing
        }
        _ => false,
    };
    if special {
        return Shape::Frame;
    }
    if bare.starts_with("goroutine ") && bare.ends_with("]:") {
        return Shape::Goroutine;
    }
    if mode == Mode::Goroutines && bare.ends_with(')') && !bare.contains(": ") {
        return Shape::Frame;
    }
    if b.iter()
        .all(|c| matches!(c, b'}' | b']' | b')' | b',' | b';'))
    {
        return Shape::Closer;
    }
    if bare.starts_with("Traceback (most recent call last)") {
        return Shape::Opens;
    }
    if indented && !place(bare) {
        return Shape::Indented;
    }
    if place(bare) {
        return Shape::Opens;
    }
    if bare.starts_with("thread '") && bare.contains("' ") && bare.contains("panicked at ") {
        return Shape::Panics;
    }
    if bare.starts_with("<--- Last few GCs") {
        return Shape::LastWords;
    }
    if bare.starts_with("During handling of the above exception")
        || bare.starts_with("The above exception was the direct cause")
    {
        return Shape::Chained;
    }
    Shape::Plain
}

/// `/app/dist/index.js:57` alone: Node says where before it says what.
fn place(bare: &str) -> bool {
    (bare.starts_with('/') || bare.starts_with("file:///") || bare.starts_with("node:"))
        && !bare.contains(' ')
        && bare
            .rsplit_once(':')
            .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
}

/// The line names an error, so what is indented under it is about it.
fn failure(bare: &str) -> bool {
    let name = bare.split([':', ' ', '(']).next().unwrap_or("");
    name.ends_with("Error")
        || name.ends_with("Exception")
        || name == "error"
        || name == "Error"
        || name == "panic"
        || name == "Uncaught"
        || name == "**"
        || bare.starts_with("fatal error:")
        || bare.starts_with("PHP Fatal error")
}

/// A line of a body as it can be shown: its indentation, no colors and no control characters.
fn tidy(text: &str) -> String {
    let deep: usize = text
        .chars()
        .take_while(|c| c.is_whitespace())
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum();
    let mut out = " ".repeat(deep.min(12));
    out.push_str(&super::sentence::clean(text, 4_000));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(at: i64, text: &str) -> Line {
        Line {
            at: at * 1_000_000,
            source: "worker".into(),
            worker: Some("courier".into()),
            group: None,
            deployment: None,
            level: Level::Error,
            text: text.into(),
            trace: None,
        }
    }

    /// Each line of `text` a line of the log, a millisecond apart; then all of it one message.
    fn both(text: &str) -> Vec<(String, usize)> {
        let read = |lines: Vec<Line>| -> Vec<(String, usize)> {
            entries(&lines, false)
                .iter()
                .map(|e| (Sentence::say(&e.sentence.template), e.body.len()))
                .collect()
        };
        let apart = read(
            text.lines()
                .enumerate()
                .map(|(i, l)| line(i as i64, l))
                .collect(),
        );
        assert_eq!(
            apart,
            read(vec![line(0, text)]),
            "one message reads as many lines do"
        );
        apart
    }

    #[test]
    fn a_node_trace_is_what_went_wrong_with_its_frames_as_the_body() {
        let said = both(
            "/app/dist/orders.js:57\n        throw new TypeError('x')\n        ^\n\nTypeError: Cannot read properties of undefined (reading 'weight')\n    at Orders.pack (/app/dist/orders.js:57:15)\n    at process.processTicksAndRejections (node:internal/process/task_queues:95:5)\n    at async /app/dist/server.js:12:3 {\n  code: 'ERR_X',\n  [cause]: Error: no weight\n      at Orders.read (/app/dist/orders.js:9:1)\n}\n\nNode.js v22.11.0",
        );
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(
            said[0].0,
            "TypeError: Cannot read properties of undefined (reading '{0}')"
        );
        assert_eq!(said[0].1, 11);
    }

    #[test]
    fn a_python_traceback_says_the_exception_raised_in_the_end() {
        let said = both(
            "Traceback (most recent call last):\n  File \"/app/orders.py\", line 57, in pack\n    weight = order[\"weight\"]\n             ~~~~~^^^^^^^^^^\nKeyError: 'weight'\n\nDuring handling of the above exception, another exception occurred:\n\nTraceback (most recent call last):\n  File \"/app/orders.py\", line 61, in <module>\n    pack(57)\nPackError: order 57 has no weight",
        );
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(said[0].0, "PackError: order {0} has no weight");
    }

    #[test]
    fn a_rust_panic_is_its_place_and_its_reason() {
        let said = both(
            "thread 'main' panicked at src/orders.rs:57:5:\nindex out of bounds: the len is 3 but the index is 57\nstack backtrace:\n   0: std::panicking::begin_panic\n             at /rustc/57/library/std/src/panicking.rs:57:5\n   1: courier::orders::pack\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace",
        );
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(
            said[0].0,
            "thread '{0}' panicked at src/orders.rs:{1}:{2}: index out of bounds: the len is {3} but the index is {4}"
        );
        // The older form has the reason on the first line, in quotes.
        let said = both(
            "thread 'tokio-runtime-worker' panicked at 'no weight', src/orders.rs:57:5\nnote: run with `RUST_BACKTRACE=1`",
        );
        assert_eq!(said.len(), 1, "{said:?}");
    }

    #[test]
    fn a_go_panic_keeps_every_goroutine() {
        let said = both(
            "panic: runtime error: index out of range [5] with length 3\n\ngoroutine 1 [running]:\nmain.pack(0x57)\n\t/app/orders.go:57 +0x1d\nmain.main()\n\t/app/main.go:12 +0x20\ncreated by main.start in goroutine 1\n\t/app/main.go:9 +0x25\nexit status 2",
        );
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(
            said[0].0,
            "panic: runtime error: index out of range [{0}] with length {1}"
        );
        assert_eq!(said[0].1, 8);
    }

    #[test]
    fn java_php_ruby_and_a_full_heap() {
        let said = both(
            "java.lang.IllegalStateException: Order 57 is packed\n\tat com.acme.Orders.pack(Orders.java:57)\n\t... 12 more\nCaused by: java.io.IOException: no shelf\n\tat com.acme.Shelf.open(Shelf.java:9)",
        );
        assert_eq!(
            said,
            [(
                "java.lang.IllegalStateException: Order {0} is packed".into(),
                4
            )]
        );
        let said = both(
            "PHP Fatal error:  Uncaught Exception: no weight in /app/orders.php:57\nStack trace:\n#0 /app/index.php(12): pack()\n#1 {main}\n  thrown in /app/orders.php on line 57",
        );
        assert_eq!(said.len(), 1, "{said:?}");
        let said = both(
            "app/orders.rb:57:in `pack': no weight (RuntimeError)\n\tfrom app/orders.rb:12:in `each'\n\tfrom bin/run:3:in `<main>'",
        );
        assert_eq!(said.len(), 1, "{said:?}");
        let said = both(
            "<--- Last few GCs --->\n\n[1:0x5c]    57 ms: Mark-sweep 510.2 (520.1) -> 509.9 MB\n[1:0x5c]    99 ms: Mark-sweep 511.2 (520.1) -> 510.9 MB\n\n<--- JS stacktrace --->\n\nFATAL ERROR: Reached heap limit Allocation failed - JavaScript heap out of memory\n----- Native stack trace -----\n 1: 0xb090e0 node::Abort() [node]\n 2: 0xa1b70e  [node]",
        );
        assert_eq!(
            said,
            [(
                "FATAL ERROR: Reached heap limit Allocation failed - JavaScript heap out of memory"
                    .into(),
                7
            )]
        );
    }

    #[test]
    fn lines_of_their_own_stay_apart() {
        let text =
            "Order 57 saved {\n  id: 57,\n  weight: 3\n}\nReady\n  courier: up\n  support: down";
        let lines: Vec<Line> = text
            .lines()
            .enumerate()
            .map(|(i, l)| line(i as i64, l))
            .collect();
        let said: Vec<_> = entries(&lines, false)
            .into_iter()
            .map(|e| (e.text, e.body.len()))
            .collect();
        assert_eq!(
            said,
            [
                ("Order 57 saved {".into(), 3),
                ("Ready".into(), 0),
                ("  courier: up".into(), 0),
                ("  support: down".into(), 0)
            ]
        );
    }

    #[test]
    fn a_sentence_before_the_first_line_leaves_no_entry() {
        let lines = [
            line(0, "    at Orders.pack (/app/orders.js:57:15)"),
            line(1, "    at run (/app/server.js:12:3)"),
            line(2, "Ready"),
        ];
        let said = entries(&lines, false);
        assert_eq!(said.len(), 1);
        assert_eq!(said[0].text, "Ready");
    }

    #[test]
    fn two_copies_writing_at_once_keep_their_own_frames() {
        let mut lines = Vec::new();
        for (i, (copy, text)) in [
            ("a", "TypeError: one"),
            ("b", "RangeError: two"),
            ("b", "    at b (/app/b.js:1:1)"),
            ("a", "    at a (/app/a.js:1:1)"),
            ("a", "    at a2 (/app/a.js:2:1)"),
        ]
        .into_iter()
        .enumerate()
        {
            let mut l = line(i as i64, text);
            l.group = Some(copy.into());
            lines.push(l);
        }
        let said = entries(&lines, false);
        assert_eq!(said.len(), 2);
        assert_eq!((said[0].body.len(), said[1].body.len()), (2, 1));
        // And a frame long after is nobody's.
        lines.truncate(1);
        lines.push(line(9_000, "    at a (/app/a.js:1:1)"));
        lines[1].group = Some("a".into());
        assert_eq!(entries(&lines, false)[0].body.len(), 0);
    }
}
