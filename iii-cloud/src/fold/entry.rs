//! Lines into entries: what a program wrote as several lines (a stack trace, a panic, a printed
//! object) is one entry, whose sentence is what went wrong and whose body is the rest.

use std::collections::HashMap;
use std::time::Instant;

use super::head::head;
use super::keys::{About, about};
use super::level;
use super::sentence::{Said, Sentence, sentence_of};
use super::words;

/// Two lines of one entry are at most this far apart.
pub(crate) const GAP: i64 = 2_000_000_000;
/// Lines of a body kept to be shown.
const BODY: usize = 60;
/// Bytes of a line of it: a message is no longer.
const MESSAGE: usize = 8 << 10;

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
    /// The machines it ran on, as iii cloud names them (`web`): every copy of the worker there has
    /// the same.
    pub group: Option<String>,
    pub deployment: Option<String>,
    pub level: Level,
    /// iii cloud gave it none: `crash` tells it is an error.
    pub raised: bool,
    pub text: String,
    pub trace: Option<String>,
}

pub struct Entry {
    /// The line that carries the sentence, by its place among the lines given.
    pub line: usize,
    /// That line's, or the one it writes itself where iii cloud read none.
    pub level: Level,
    pub sentence: Sentence,
    /// The sentence's own text, as it was written.
    pub text: String,
    pub body: Vec<String>,
    /// The first line that says what caused it, when it is one of its own.
    pub cause: Option<usize>,
    /// It only goes on with one that isn't among the lines: `Caused by: …`.
    pub orphan: bool,
}

/// An entry being put together. Its words are read last, when all it says is known.
#[derive(Default)]
struct Draft {
    line: usize,
    /// A JSON line: read when its words are.
    json: bool,
    /// Whether it is about a failure, when that is known.
    failing: Option<bool>,
    /// What it says; empty until a trace says what went wrong.
    said: String,
    /// The other lines of its message: they say why, when it is about a failure.
    more: String,
    /// The fields of a JSON line, and of the object an error is printed with.
    fields: Vec<(String, Said)>,
    /// What caused it, the root last.
    causes: Vec<String>,
    cause: Option<usize>,
    orphan: bool,
    /// The level a JSON line gives itself.
    level: Option<Level>,
    body: Vec<String>,
    /// Its lines came among another trace's.
    mixed: bool,
    /// Another exception named just before it, with no frame between them: the next frame may be of either.
    rival: Option<usize>,
}

/// What the lines after an entry may still be.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    /// A sentence of its own: only a frame goes on with it.
    Plain,
    /// Inside a trace: frames, indented lines and closing brackets go on with it.
    Trace,
    /// A printed object is open: what is indented goes on with it.
    Object,
    /// Goroutines: `main.main()` is a frame, though it isn't indented.
    Goroutines,
}

/// What a trace that began without its reason waits for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wait {
    /// `Traceback …`: a line that names an exception.
    Exception,
    /// The `Traceback` of another one, raised meanwhile.
    Another,
    /// `/app/index.js:57`: the line of the code, then one that names an exception.
    Code,
    /// `thread 'main' panicked at …:`: the very next line, whatever it says.
    Panic,
    /// The engine's last words (`<--- Last few GCs --->`): `FATAL ERROR: …`.
    Heap,
}

/// An entry that may go on.
#[derive(Clone, Copy)]
struct Open {
    /// None: the frames of a sentence before the first line.
    draft: Option<usize>,
    mode: Mode,
    at: i64,
}

struct Waiting {
    draft: usize,
    wait: Wait,
    level: Level,
    at: i64,
    /// The line of the stream that last was part of it.
    seen: usize,
}

/// The lines of one worker on one group of machines, about one request. Copies of the worker may
/// write in it at once: a line goes on with an entry only when it can be of no other.
#[derive(Default)]
struct Stream {
    /// The last entry of each level.
    open: [Option<Open>; 4],
    waiting: Vec<Waiting>,
    /// `Caused by:` alone: the indented lines after it are the causes of this entry.
    causing: Option<usize>,
    /// The entry the message being read is part of.
    current: Option<usize>,
    /// Lines read.
    seen: usize,
}

/// Traces waited for at once; one more, and the oldest says what it said.
const WAITING: usize = 8;
/// Causes kept of one entry, and told: the first two and the last four, where the root is.
const CAUSES: usize = 40;
const TOLD: usize = 6;
/// Bytes of all a message says.
const SAID: usize = 16 << 10;
/// Entries told, the newest, even when there is no time left.
const LEAST: usize = 100;

/// The lines as entries, in the order of the lines their sentences are in. `lines` come oldest
/// first. Frames whose sentence isn't among the lines make no entry, unless `loose`: the lines are
/// what a search found, so each stands for itself.
pub fn entries(lines: &[Line], loose: bool) -> Vec<Entry> {
    entries_until(lines, loose, None).0
}

/// `entries`, read from the newest back until `until`. When that comes before the oldest: also the
/// time of the last one read; all that was written at that moment is read.
pub fn entries_until(
    lines: &[Line],
    loose: bool,
    until: Option<Instant>,
) -> (Vec<Entry>, Option<i64>) {
    let mut machine = Machine {
        lines,
        loose,
        drafts: Vec::with_capacity(lines.len()),
    };
    let mut streams: HashMap<[&str; 5], Stream> = HashMap::new();
    for (index, line) in lines.iter().enumerate() {
        let stream = [
            line.source.as_str(),
            line.worker.as_deref().unwrap_or(""),
            line.group.as_deref().unwrap_or(""),
            line.deployment.as_deref().unwrap_or(""),
            line.trace.as_deref().unwrap_or(""),
        ];
        machine.message(streams.entry(stream).or_default(), index);
    }
    let mut drafts: Vec<Draft> = machine.drafts.into_iter().flatten().collect();
    drafts.sort_by_key(|d| d.line);
    let mut entries: Vec<Entry> = Vec::with_capacity(drafts.len());
    let mut cut = None;
    for draft in drafts.into_iter().rev() {
        if entries.len() >= LEAST
            && until.is_some_and(|until| Instant::now() >= until)
            && let Some(last) = entries.last().map(|e| lines[e.line].at)
            && lines[draft.line].at < last
        {
            cut = Some(last);
            break;
        }
        let line = &lines[draft.line];
        entries.push(draft.read(line));
    }
    entries.reverse();
    (entries, cut)
}

struct Machine<'a> {
    lines: &'a [Line],
    loose: bool,
    drafts: Vec<Option<Draft>>,
}

/// Where a line goes on.
enum On {
    Waiting(usize),
    Open(usize),
    /// In one of several traces, and nothing says which.
    Any,
}

impl Machine<'_> {
    fn message(&mut self, stream: &mut Stream, index: usize) {
        let line = &self.lines[index];
        stream.expire(line.at);
        stream.current = None;
        let plain = line.text.trim();
        // A JSON line says all of its own.
        if plain.starts_with('{') && plain.ends_with('}') && plain.len() > 2 {
            let draft = self.begin(index, String::new());
            if let Some(Some(d)) = self.drafts.get_mut(draft) {
                d.json = true;
            }
            stream.open(line, Some(draft), Mode::Plain);
            return;
        }
        let mut first = true;
        for text in line.text.lines().filter(|t| !t.trim().is_empty()) {
            self.feed(stream, index, text, first);
            first = false;
        }
    }

    fn begin(&mut self, line: usize, said: String) -> usize {
        self.drafts.push(Some(Draft {
            line,
            said,
            ..Draft::default()
        }));
        self.drafts.len() - 1
    }

    /// Lines that may be this one's or another's were found: neither tells them, nor does a rival.
    fn mix(&mut self, draft: usize) {
        let mut next = Some(draft);
        while let Some(at) = next
            && let Some(Some(d)) = self.drafts.get_mut(at)
            && !d.mixed
        {
            d.mixed = true;
            next = d.rival;
        }
    }

    fn body(&mut self, draft: usize, text: &str) {
        if let Some(Some(d)) = self.drafts.get_mut(draft)
            && d.body.len() < BODY
        {
            d.body.push(tidy(text));
        }
    }

    /// One line of a message, never empty. `first`: the message begins with it.
    fn feed(&mut self, stream: &mut Stream, index: usize, text: &str, first: bool) {
        let line = &self.lines[index];
        let bare = text.trim();
        stream.seen += 1;
        let seen = stream.seen;
        let traced = !stream.waiting.is_empty()
            || stream.open.iter().flatten().any(|o| o.mode != Mode::Plain);
        let go = stream
            .open
            .iter()
            .flatten()
            .any(|o| o.mode == Mode::Goroutines);
        let mut shape = shape(text, bare, traced, go);
        // In the middle of a message a place is a frame.
        if !first && shape == Shape::Opens && place(bare) {
            shape = Shape::Frame;
        }
        // What the traces that wait for it say in the end.
        let current = stream.current;
        let reason = stream.waiting.iter().position(|w| {
            let inside = !first && current == Some(w.draft);
            (inside || w.level == line.level || line.raised)
                && match w.wait {
                    Wait::Exception | Wait::Another => {
                        shape == Shape::Plain && (inside || exceptional(bare))
                    }
                    Wait::Code => shape == Shape::Plain && exceptional(bare),
                    Wait::Panic => {
                        w.seen + 1 == seen && matches!(shape, Shape::Plain | Shape::Indented)
                    }
                    Wait::Heap => bare.starts_with("FATAL ERROR"),
                }
        });
        if let Some(at) = reason {
            let waiting = stream.waiting.remove(at);
            if let Some(Some(draft)) = self.drafts.get_mut(waiting.draft) {
                if !draft.said.is_empty() {
                    // `thread 'main' panicked at src/main.rs:57:5:`, then why.
                    draft.said.push(' ');
                }
                draft.said.push_str(inner(bare));
                draft.line = index;
            }
            stream.open(line, Some(waiting.draft), Mode::Trace);
            return;
        }
        // The line of the code under its place; the numbers above the engine's last words.
        let own = stream.waiting.iter().position(|w| {
            w.level == line.level
                && match w.wait {
                    Wait::Code => {
                        w.seen + 1 == seen
                            && matches!(shape, Shape::Plain | Shape::Indented)
                            && self.drafts[w.draft]
                                .as_ref()
                                .is_some_and(|d| d.body.len() == 1)
                    }
                    Wait::Heap => bare.starts_with(['[', '<']),
                    _ => false,
                }
        });
        if let Some(at) = own {
            let draft = stream.touch(at, line.at);
            return self.body(draft, text);
        }
        // Each exception of a group of them.
        if bare.starts_with('|') && exceptional(bare) {
            shape = Shape::Cause(inner(bare));
        }
        let causing = stream.causing.take();
        match shape {
            Shape::Opens | Shape::LastWords => {
                let again = stream.waiting.iter().position(|w| {
                    w.wait == Wait::Another && (w.level == line.level || line.raised)
                });
                if let Some(at) = again.filter(|_| shape == Shape::Opens) {
                    stream.waiting[at].wait = Wait::Exception;
                    let draft = stream.touch(at, line.at);
                    return self.body(draft, text);
                }
                let draft = self.begin(index, String::new());
                self.body(draft, text);
                let wait = match shape {
                    Shape::LastWords => Wait::Heap,
                    _ if place(bare) => Wait::Code,
                    _ => Wait::Exception,
                };
                stream.wait(line, draft, wait);
            }
            Shape::Panics if bare.ends_with(':') => {
                let draft = self.begin(index, bare.to_string());
                stream.wait(line, draft, Wait::Panic);
            }
            Shape::Panics => {
                let draft = self.begin(index, bare.to_string());
                stream.open(line, Some(draft), Mode::Trace);
            }
            Shape::Plain => {
                if !first && let Some(draft) = current {
                    self.body(draft, text);
                    if let Some(Some(d)) = self.drafts.get_mut(draft)
                        && d.more.len() < SAID
                    {
                        d.more.push(' ');
                        d.more.push_str(bare);
                    }
                    return;
                }
                let mode = if bare.ends_with(['{', '[', '(']) {
                    Mode::Object
                } else if failure(bare) || exceptional(bare) {
                    Mode::Trace
                } else {
                    Mode::Plain
                };
                let rival = stream.last().filter(|last| {
                    exceptional(bare)
                        && self.drafts[*last]
                            .as_ref()
                            .is_some_and(|d| !d.json && d.body.is_empty() && exceptional(&d.said))
                });
                let draft = self.begin(index, bare.to_string());
                stream.open(line, Some(draft), mode);
                if let Some(Some(d)) = self.drafts.get_mut(draft) {
                    d.rival = rival;
                }
            }
            _ => self.goes_on(stream, index, text, &shape, first, causing),
        }
    }

    /// A frame, an indented line, a cause: part of an entry before it, or of none.
    fn goes_on(
        &mut self,
        stream: &mut Stream,
        index: usize,
        text: &str,
        shape: &Shape<'_>,
        first: bool,
        causing: Option<usize>,
    ) {
        let line = &self.lines[index];
        let bare = text.trim();
        let on = stream.on(shape, line.level, first);
        let (draft, mode) = match on {
            Some(On::Waiting(at)) => (Some(stream.touch(at, line.at)), None),
            Some(On::Any) => {
                for waiting in &stream.waiting {
                    self.mix(waiting.draft);
                }
                return;
            }
            Some(On::Open(level)) => {
                let Some(open) = &mut stream.open[level] else {
                    return;
                };
                open.at = line.at;
                let rival = open.draft.filter(|d| {
                    first && self.drafts[*d].as_ref().is_some_and(|d| d.rival.is_some())
                });
                if let Some(draft) = rival {
                    return self.mix(draft);
                }
                open.mode = match shape {
                    Shape::Goroutine => Mode::Goroutines,
                    Shape::Frame | Shape::Cause(_) if open.mode == Mode::Plain => Mode::Trace,
                    Shape::Closer if open.mode == Mode::Object => Mode::Plain,
                    _ => open.mode,
                };
                (open.draft, Some(open.mode))
            }
            None if *shape == Shape::Indented || *shape == Shape::Chained || self.loose => {
                let draft = self.begin(index, bare.to_string());
                if let Some(Some(d)) = self.drafts.get_mut(draft) {
                    d.orphan = *shape == Shape::Chained;
                }
                return stream.open(line, Some(draft), Mode::Plain);
            }
            // The frames of a sentence before the first line.
            None => {
                stream.open(line, None, Mode::Trace);
                (None, None)
            }
        };
        stream.current = draft;
        let Some(at) = draft else {
            // `Caused by: …` says what went wrong, though what it caused was before the first line.
            if let Shape::Cause(cause) = shape
                && !cause.is_empty()
            {
                let draft = self.begin(index, bare.to_string());
                if let Some(Some(d)) = self.drafts.get_mut(draft) {
                    d.orphan = true;
                }
                stream.open(line, Some(draft), Mode::Trace);
            }
            return;
        };
        self.body(at, text);
        let Some(Some(draft)) = self.drafts.get_mut(at) else {
            return;
        };
        let indented = text.starts_with([' ', '\t']);
        let cause = match shape {
            Shape::Cause("") => {
                stream.causing = Some(at);
                None
            }
            Shape::Cause(cause) => Some(*cause),
            Shape::Chained if mode.is_some() => {
                // Another trace follows, and it says what was raised in the end.
                let said = std::mem::take(&mut draft.said);
                draft.body.insert(draft.body.len() - 1, tidy(&said));
                if draft.causes.len() < CAUSES {
                    draft.causes.push(said);
                }
                draft.more.clear();
                stream.open.iter_mut().for_each(|open| {
                    if open.is_some_and(|o| o.draft == Some(at)) {
                        *open = None;
                    }
                });
                stream.wait(line, at, Wait::Another);
                None
            }
            // `    0: no weight`, one under the other.
            _ if indented && causing == Some(at) => {
                stream.causing = causing;
                let digits = bare.bytes().take_while(u8::is_ascii_digit).count();
                Some(match digits {
                    0 => bare,
                    n => bare[n..].trim_start_matches([':', ' ']),
                })
            }
            // `code: 'ERR_X',` of the object an error is printed with.
            Shape::Indented if mode.is_some() => {
                if let Some(field) = property(bare)
                    && draft.fields.len() < CAUSES
                    && !draft.fields.contains(&field)
                {
                    draft.fields.push(field);
                }
                (mode == Some(Mode::Trace) && exceptional(bare)).then(|| inner(bare))
            }
            _ => None,
        };
        if let Some(cause) = cause.filter(|c| !c.is_empty())
            && draft.causes.len() < CAUSES
            && draft.causes.last().is_none_or(|c| c != cause)
        {
            draft.causes.push(cause.to_string());
            if first && draft.cause.is_none() {
                draft.cause = Some(index);
            }
        }
    }
}

impl Stream {
    fn expire(&mut self, at: i64) {
        let gone = |then: i64| at.saturating_sub(then) > GAP;
        for open in &mut self.open {
            if open.is_some_and(|o| gone(o.at)) {
                *open = None;
            }
        }
        self.waiting.retain(|w| !gone(w.at));
    }

    fn open(&mut self, line: &Line, draft: Option<usize>, mode: Mode) {
        self.current = draft;
        self.causing = None;
        self.open[line.level as usize] = Some(Open {
            draft,
            mode,
            at: line.at,
        });
    }

    /// The entry written last, if it may still go on.
    fn last(&self) -> Option<usize> {
        let open = self.open.iter().flatten().max_by_key(|o| (o.at, o.draft));
        open.and_then(|o| o.draft)
    }

    fn wait(&mut self, line: &Line, draft: usize, wait: Wait) {
        self.current = Some(draft);
        if self.waiting.len() >= WAITING {
            self.waiting.remove(0);
        }
        self.waiting.push(Waiting {
            draft,
            wait,
            level: line.level,
            at: line.at,
            seen: self.seen,
        });
    }

    fn touch(&mut self, waiting: usize, at: i64) -> usize {
        let waiting = &mut self.waiting[waiting];
        waiting.at = at;
        waiting.seen = self.seen;
        self.current = Some(waiting.draft);
        waiting.draft
    }

    /// The entry a line of `shape` goes on with: the one of its message, a trace of its level, a
    /// trace, then any entry when it can only be a frame.
    fn on(&self, shape: &Shape<'_>, level: Level, first: bool) -> Option<On> {
        let level = level as usize;
        if !first && let Some(current) = self.current {
            let waiting = self.waiting.iter().position(|w| w.draft == current);
            return waiting.map(On::Waiting).or_else(|| {
                let open = |o: &Option<Open>| o.is_some_and(|o| o.draft == Some(current));
                self.open.iter().position(open).map(On::Open)
            });
        }
        let waiting = |same: bool| {
            let mut all = self
                .waiting
                .iter()
                .enumerate()
                .filter(|(_, w)| !same || w.level as usize == level);
            let found = all.next().map(|(at, _)| at)?;
            Some(all.next().map_or(On::Waiting(found), |_| On::Any))
        };
        let traced = |level: &usize| {
            self.open[*level].is_some_and(|o| {
                o.mode != Mode::Plain && (*shape != Shape::Chained || o.mode == Mode::Trace)
            })
        };
        // The levels, the last written first.
        let mut levels = [0, 1, 2, 3];
        levels.sort_by_key(|l| std::cmp::Reverse(self.open[*l].map(|o| o.at)));
        let framed = matches!(
            shape,
            Shape::Frame | Shape::Closer | Shape::Goroutine | Shape::Cause(_)
        );
        waiting(true)
            .or_else(|| Some(level).filter(traced).map(On::Open))
            .or_else(|| waiting(false))
            .or_else(|| levels.iter().copied().find(traced).map(On::Open))
            .or_else(|| {
                let plain = |l: &usize| framed && self.open[*l].is_some();
                Some(level)
                    .filter(plain)
                    .or_else(|| levels.iter().copied().find(plain))
                    .map(On::Open)
            })
    }
}

impl Draft {
    /// A trace whose reason never came says its first line, and the last place it was in.
    fn settle(&mut self) {
        if self.json || !self.said.is_empty() || self.body.is_empty() {
            return;
        }
        let place = self.body.iter().rev().map(|l| l.trim_start());
        let last = place
            .clone()
            .find(|l| l.starts_with("File \"") || l.starts_with("at "));
        let last = last.map_or_else(String::new, |l| format!(" {l}"));
        self.said = self.body.remove(0) + &last;
    }

    /// Its words, and what is shown of it.
    fn read(mut self, line: &Line) -> Entry {
        let loud = line.level >= Level::Warn;
        if self.json {
            self = Draft::of_json(line, loud, self);
        }
        self.settle();
        // iii cloud's own word for a line it knows no level of.
        let own = self.level.or_else(|| level::of_text(&line.text));
        let own = own.filter(|_| line.level == Level::Info);
        let failing = self.failing.unwrap_or_else(|| {
            loud || !self.causes.is_empty()
                || words::errorish(&self.said)
                || !self.more.is_empty() && words::errorish(&self.more)
        });
        let text = tidy(&self.said);
        let mut said = self.said;
        if failing {
            said.push_str(&self.more);
        }
        let mut sentence = sentence_of(&said, failing);
        if failing || self.json {
            sentence.fields(&self.fields, failing);
        }
        let causes = self.causes.len();
        for (at, cause) in self.causes.iter().enumerate() {
            if at < 2 || at + (TOLD - 2) >= causes {
                sentence.join(" Caused by: ", sentence_of(cause, true));
            }
        }
        if self.mixed {
            self.body = vec![
                "Two traces were written at the same time: their lines can't be told apart.".into(),
            ];
        }
        Entry {
            line: self.line,
            level: own.unwrap_or(line.level),
            sentence,
            text,
            body: self.body,
            cause: self.cause,
            orphan: self.orphan,
        }
    }

    /// A JSON line's own entry; `before` has the frames written after it.
    fn of_json(line: &Line, loud: bool, before: Draft) -> Draft {
        let head = head(&line.text, loud);
        let mut draft = Draft::of_text(line, &head.text);
        draft.fields.splice(..0, head.fields);
        draft.failing = head.failing;
        draft.level = head.level;
        if let Some(stack) = head.stack {
            let trace = Draft::of_text(line, &stack);
            // `TypeError: no weight` says what `no weight` did already.
            let first = trace.said.as_str();
            let said = first.split_once(": ").map_or(first, |(_, said)| said);
            if draft.said.is_empty() {
                draft.said = trace.said;
                draft.more = trace.more;
            } else if !draft.said.contains(said) && !draft.more.contains(said) {
                draft.said.push_str(": ");
                draft.said.push_str(first);
                draft.more.push_str(&trace.more);
            }
            draft.causes.extend(trace.causes);
            draft.fields.extend(trace.fields);
            draft.body = trace.body;
        }
        draft.body.extend(before.body);
        draft.body.truncate(BODY);
        draft.line = before.line;
        draft.json = true;
        draft
    }

    /// A text read alone, as one entry.
    fn of_text(line: &Line, text: &str) -> Draft {
        let alone = [Line {
            text: String::new(),
            source: String::new(),
            worker: None,
            group: None,
            deployment: None,
            trace: None,
            ..*line
        }];
        let mut machine = Machine {
            lines: &alone,
            loose: true,
            drafts: Vec::new(),
        };
        let mut stream = Stream::default();
        let mut first = true;
        for text in text.lines().filter(|t| !t.trim().is_empty()) {
            machine.feed(&mut stream, 0, text, first);
            first = false;
        }
        let mut drafts = machine.drafts.into_iter().flatten();
        let mut draft = drafts.next().unwrap_or_default();
        // `pack failed`, then a whole trace under it: the trace says why.
        for under in drafts {
            draft.causes.push(under.said);
            draft.causes.extend(under.causes);
            draft.body.extend(under.body);
        }
        draft.causes.truncate(CAUSES);
        draft.body.truncate(BODY);
        draft.settle();
        draft
    }
}

/// `code: 'ERR_X',` of a printed object, when it says why.
fn property(bare: &str) -> Option<(String, Said)> {
    let (key, value) = bare.split_once(": ")?;
    let key = key.trim_matches(['"', '\'']);
    let named = !key.is_empty()
        && key.len() <= 40
        && key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_');
    let value = value.trim().trim_end_matches(',').trim_matches(['"', '\'']);
    let word = !value.is_empty()
        && value.len() <= 60
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c));
    (named && word && about(&["err"], key) == About::Why)
        .then(|| (key.to_string(), Said::Code(value.to_string())))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape<'a> {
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
    /// `Caused by: java.io.IOException: disk full`, and what it says.
    Cause(&'a str),
}

/// What `Caused by:` and its like say.
fn cause(bare: &str, indented: bool, traced: bool) -> Option<&str> {
    let after = |start: &str| {
        bare.get(..start.len())
            .filter(|s| s.eq_ignore_ascii_case(start))
            .map(|_| bare[start.len()..].trim())
    };
    if let Some(cause) = after("caused by:") {
        return Some(cause);
    }
    if !traced {
        return None;
    }
    if let Some(cause) = after("---> ").or_else(|| after("Suppressed: ")) {
        return Some(cause);
    }
    if indented && let Some(cause) = after("[cause]: ").or_else(|| after("panic: ")) {
        return Some(cause.trim_end_matches('{').trim_end()).filter(|c| !c.is_empty());
    }
    after("Next ").filter(|next| exceptional(next))
}

/// A line in the middle of a long text that says why it failed.
pub fn tells_why(line: &str) -> bool {
    let bare = line.trim();
    let indented = line.starts_with([' ', '\t']);
    cause(bare, indented, true).is_some() || !indented && exceptional(bare)
}

fn shape<'a>(text: &str, bare: &'a str, traced: bool, go: bool) -> Shape<'a> {
    let b = bare.as_bytes();
    let indented = text.starts_with([' ', '\t']);
    // `[` is `{` here.
    if matches!(b[0] | 0x20, b'c' | b's' | b'n' | b'p' | b'-' | b'{')
        && let Some(cause) = cause(bare, indented, traced)
    {
        return Shape::Cause(cause);
    }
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
            digits > 0 && traced && b.get(1 + digits) == Some(&b' ')
        }
        b'.' => bare.starts_with("... ") && traced,
        b'^' | b'~' => b.iter().all(|c| matches!(c, b'^' | b'~' | b' ')),
        b'0'..=b'9' => {
            // Rust's and V8's `12: std::…`.
            let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
            digits <= 3
                && bare[digits..].starts_with(": ")
                && (indented && traced || bare[digits + 2..].starts_with("0x"))
        }
        b'n' => bare.starts_with("note: ") && traced,
        b's' => bare == "stack backtrace:",
        b'S' => bare == "Stack trace:" || bare == "Stack backtrace:",
        b'c' => bare.starts_with("created by ") && traced,
        b'e' => bare.starts_with("exit status ") && go,
        b'N' => bare.starts_with("Node.js v") && traced,
        b'[' => {
            (bare.starts_with("[signal ") || bare == "[cause]: {" || bare == "[errors]: [")
                && traced
        }
        b'<' => bare.starts_with("<--- JS stacktrace"),
        b'-' => {
            (bare.starts_with("----- ") || bare.starts_with("--- End of ")) && traced
                || bare.starts_with("--> ") && indented && traced
        }
        b'|' | b'+' => {
            // Python's groups of exceptions draw their traces inside a box.
            traced && {
                let inner = inner(bare);
                inner.is_empty() || inner.starts_with("File \"") || !exceptional(inner)
            }
        }
        _ => false,
    };
    if special {
        return Shape::Frame;
    }
    if bare.starts_with("goroutine ") && bare.ends_with("]:") {
        return Shape::Goroutine;
    }
    if go && bare.ends_with(')') && !bare.contains(": ") {
        return Shape::Frame;
    }
    if b.iter()
        .all(|c| matches!(c, b'}' | b']' | b')' | b',' | b';'))
    {
        return Shape::Closer;
    }
    if inner(bare).starts_with("Traceback (most recent call last)")
        || inner(bare).starts_with("Exception Group Traceback (most recent")
    {
        return Shape::Opens;
    }
    if place(bare) {
        return Shape::Opens;
    }
    if traced && b[0] == b'|' {
        return Shape::Plain;
    }
    if indented {
        return Shape::Indented;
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

/// A line without the box Python draws around a group of exceptions.
pub(super) fn inner(bare: &str) -> &str {
    if bare.starts_with(['|', '+']) {
        bare.trim_start_matches(['|', '+', '-', ' '])
    } else {
        bare
    }
}

/// `KeyError: 'weight'`, `django.db.utils.OperationalError: …`, `Error [ERR_X]: …`,
/// `KeyboardInterrupt`: the name of an exception, and what it says. Not `Order: 57`, nor `INFO: …`.
pub(super) fn exceptional(bare: &str) -> bool {
    const ENDS: [&str; 14] = [
        "Error",
        "Exception",
        "Warning",
        "Interrupt",
        "Exit",
        "Iteration",
        "Timeout",
        "Failure",
        "Fault",
        "NotFound",
        "NotExist",
        "Empty",
        "Full",
        "Group",
    ];
    let bare = inner(bare);
    let bare = bare.strip_prefix("Uncaught ").unwrap_or(bare);
    let end = bare
        .bytes()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'$' | b':'))
        .count();
    let name = bare[..end].trim_end_matches(':');
    let rest = &bare[name.len()..];
    let said = rest.starts_with(": ") || rest == ":";
    let coded = rest.starts_with(" [") && rest.contains("]: ");
    if name.is_empty() || name.len() > 120 || !(rest.is_empty() || said || coded) {
        return false;
    }
    let last = name.rsplit(['.', ':', '$']).next().unwrap_or("");
    last.bytes().any(|c| c.is_ascii_lowercase())
        && last.as_bytes()[0].is_ascii_uppercase()
        && (ENDS
            .iter()
            .any(|e| last.ends_with(e) && (said || name.len() > e.len()))
            || said && (last.len() < name.len() || words::camel(last)))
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
    out.push_str(&super::sentence::clean(text, MESSAGE));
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
            raised: false,
            text: text.into(),
            trace: None,
        }
    }

    /// There is no time left: the newest are told, with all of the moment the last of them was written in.
    #[test]
    fn what_is_read_until_a_time_ends_with_a_whole_moment() {
        let late = Instant::now();
        let read = |lines: &[Line]| {
            let (entries, cut) = entries_until(lines, false, Some(late));
            (entries.len(), cut.map(|at| at / 1_000_000))
        };
        let text = |n: usize| format!("Order {n} refused");
        // More of one moment than are told when there is no time.
        let one: Vec<Line> = (0..LEAST + 50).map(|n| line(5, &text(n))).collect();
        assert_eq!(read(&one), (LEAST + 50, None));
        let older = [line(1, "no van"), line(2, "no ink")];
        let all = [&older[..], &one[..]].concat();
        assert_eq!(read(&all), (LEAST + 50, Some(5)));
        let apart: Vec<Line> = (0..LEAST + 50).map(|n| line(n as i64, &text(n))).collect();
        assert_eq!(read(&apart), (LEAST, Some(50)));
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
            "TypeError: Cannot read properties of undefined (reading 'weight') code=ERR_X Caused by: Error: no weight"
        );
        assert_eq!(said[0].1, 11);
    }

    #[test]
    fn a_python_traceback_says_the_exception_raised_in_the_end() {
        let said = both(
            "Traceback (most recent call last):\n  File \"/app/orders.py\", line 57, in pack\n    weight = order[\"weight\"]\n             ~~~~~^^^^^^^^^^\nKeyError: 'weight'\n\nDuring handling of the above exception, another exception occurred:\n\nTraceback (most recent call last):\n  File \"/app/orders.py\", line 61, in <module>\n    pack(57)\nPackError: order 57 has no weight",
        );
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(
            said[0].0,
            "PackError: order {0} has no weight Caused by: KeyError: 'weight'"
        );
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
                "java.lang.IllegalStateException: Order {0} is packed Caused by: java.io.IOException: no shelf".into(),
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
                ("courier: up".into(), 0),
                ("support: down".into(), 0)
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

    /// The lines of a log, each with its level: what is said, how loud, by which line, and under it.
    fn log(lines: &[(Level, &str)]) -> Vec<(String, Level, usize, Vec<String>)> {
        let lines: Vec<Line> = lines
            .iter()
            .enumerate()
            .map(|(i, (level, text))| Line {
                level: *level,
                ..line(i as i64, text)
            })
            .collect();
        entries(&lines, false)
            .into_iter()
            .map(|e| {
                let say = Sentence::say(&e.sentence.template);
                (say, e.level, e.line, e.body)
            })
            .collect()
    }

    const TRACE: [&str; 4] = [
        "Traceback (most recent call last):",
        "  File \"/app/orders.py\", line 57, in pack",
        "    pack(order)",
        "ValueError: no weight",
    ];

    /// Two requests at once: a line in the middle of another's trace is its own, wherever it falls.
    /// Two exceptions, then the frames of both: they are given to neither, unless a trace or a
    /// machine ties each to its own.
    #[test]
    fn frames_after_two_exceptions_are_given_to_neither() {
        for text in [
            "TypeError: no weight\nRangeError: too heavy\n    at pack (/app/a.js:1:2)\n    at ship (/app/b.js:1:2)",
            "java.lang.IllegalStateException: no weight\njava.io.IOException: disk full\n\tat c.a.Shop.pack(Shop.java:57)\n\tat c.a.Disk.write(Disk.java:9)",
        ] {
            let mut lines: Vec<Line> = text
                .lines()
                .enumerate()
                .map(|(i, l)| line(i as i64, l))
                .collect();
            let found = entries(&lines, false);
            assert_eq!(found.len(), 2);
            for entry in &found {
                assert!(entry.body.len() == 1, "{:?}", entry.body);
                assert!(entry.body[0].starts_with("Two traces"), "{:?}", entry.body);
            }
            for tie in [true, false] {
                for (n, line) in lines.iter_mut().enumerate() {
                    let which = Some(format!("{}", n % 2));
                    (line.trace, line.group) = match tie {
                        true => (which, None),
                        false => (None, which),
                    };
                }
                let found = entries(&lines, false);
                let bodies: Vec<usize> = found.iter().map(|e| e.body.len()).collect();
                assert_eq!(bodies, [1, 1]);
                assert!(!found[0].body[0].starts_with("Two traces"));
                assert_ne!(found[0].body, found[1].body);
            }
        }
        // One that had its frames already is over: what comes next is the second's.
        let text = "TypeError: no weight\n    at pack (/app/a.js:1:2)\nRangeError: too heavy\n    at ship (/app/b.js:1:2)";
        let lines: Vec<Line> = text
            .lines()
            .enumerate()
            .map(|(i, l)| line(i as i64, l))
            .collect();
        let found = entries(&lines, false);
        assert_eq!(found[0].body, ["    at pack (/app/a.js:1:2)"]);
        assert_eq!(found[1].body, ["    at ship (/app/b.js:1:2)"]);
    }

    /// The window began in the middle of a trace: its cause says what went wrong, its frames nothing.
    #[test]
    fn a_cause_without_what_it_caused_is_told() {
        let lines: Vec<Line> = [
            "\tat c.a.Shop.pack(Shop.java:57)",
            "Caused by: java.io.IOException: disk full",
            "\tat c.a.Disk.write(Disk.java:9)",
        ]
        .iter()
        .enumerate()
        .map(|(i, l)| line(i as i64, l))
        .collect();
        for lines in [&lines[..], &lines[1..]] {
            let found = entries(lines, false);
            assert_eq!(found.len(), 1);
            assert_eq!(
                found[0].sentence.template,
                "Caused by: java.io.IOException: disk full"
            );
            assert_eq!(found[0].body, ["    at c.a.Disk.write(Disk.java:9)"]);
        }
    }

    #[test]
    fn a_line_of_another_request_is_never_the_reason_of_a_trace() {
        use Level::{Error, Info};
        for at in 1..4 {
            for (level, text, says) in [
                (Info, "Order 57 accepted", "Order {0} accepted"),
                (Error, "Order 57 refused", "Order {0} refused"),
                (Info, "KeyError: 'city'", "KeyError: 'city'"),
                (Info, "INFO: 10.0.0.7 - ready", "INFO: {0} - ready"),
                (Error, "{\"msg\":\"van is late\"}", "van is late"),
            ] {
                let mut lines = TRACE.map(|l| (Error, l)).to_vec();
                lines.insert(at, (level, text));
                let said = log(&lines);
                let own = said.iter().find(|s| s.2 == at).unwrap();
                assert_eq!((own.0.as_str(), own.1), (says, level), "{at}: {said:?}");
                assert!(own.3.is_empty(), "{said:?}");
                let trace = said.iter().find(|s| s.2 == 4).unwrap();
                assert_eq!(
                    (trace.0.as_str(), trace.1, trace.3.len(), said.len()),
                    ("ValueError: no weight", Error, 3, 2),
                    "{at} {text}: {said:?}"
                );
            }
        }
    }

    #[test]
    fn two_traces_at_once_keep_their_reasons_and_show_no_frames_of_the_other() {
        let said = log(&[
            (Level::Error, TRACE[0]),
            (Level::Error, TRACE[0]),
            (Level::Error, TRACE[1]),
            (Level::Error, "  File \"/app/shop.py\", line 9, in ship"),
            (Level::Error, TRACE[3]),
            (Level::Error, "KeyError: 'city'"),
        ]);
        let says: Vec<_> = said.iter().map(|s| (s.0.as_str(), s.2)).collect();
        assert_eq!(
            says,
            [("ValueError: no weight", 4), ("KeyError: 'city'", 5)]
        );
        for s in &said {
            assert_eq!(s.3.len(), 1, "{said:?}");
            assert!(s.3[0].starts_with("Two traces"), "{said:?}");
        }
        // With their requests known, each has its own.
        let mut lines: Vec<Line> = Vec::new();
        for (i, text) in TRACE.into_iter().enumerate() {
            for trace in ["a", "b"] {
                lines.push(Line {
                    trace: Some(trace.into()),
                    ..line(i as i64, text)
                });
            }
        }
        lines[7].text = "KeyError: 'city'".into();
        let said = entries(&lines, false);
        assert_eq!(said.len(), 2);
        assert!(said.iter().all(|e| e.body.len() == 3));
    }

    /// What a visitor wrote never gives a line's worker, level or time to another.
    #[test]
    fn a_text_that_looks_like_a_trace_moves_no_line() {
        use Level::{Error, Info, Warn};
        for text in [
            "Traceback (most recent call last):",
            "/app/dist/index.js:57",
            "<--- Last few GCs --->",
            "TypeError: x",
            "goroutine 1 [running]:",
            "Order 57 saved {",
            "Caused by:",
            "During handling of the above exception, another exception occurred:",
            "thread 'main' panicked at src/a.rs:57:5:",
        ] {
            let said = log(&[
                (Info, text),
                (Error, "disk full"),
                (Warn, "Van is late"),
                (Info, "Order 58 accepted"),
            ]);
            for (says, level, at) in [
                ("disk full", Error, 1),
                ("Van is late", Warn, 2),
                ("Order {0} accepted", Info, 3),
            ] {
                let own = said.iter().find(|s| s.2 == at);
                let own = own.unwrap_or_else(|| panic!("{text}: {said:?}"));
                assert_eq!(own.1, level, "{text}: {said:?}");
                assert!(own.0.ends_with(says), "{text}: {said:?}");
            }
        }
    }

    /// The level is that of the line that says it: a louder frame, or none, changes no sentence.
    #[test]
    fn a_louder_frame_leaves_the_level_of_the_sentence() {
        let whole = log(&[
            (Level::Info, "TypeError: no weight"),
            (Level::Error, "    at pack (/app/a.js:57:5)"),
        ]);
        let alone = log(&[(Level::Info, "TypeError: no weight")]);
        assert_eq!(whole.len(), 1);
        assert_eq!((&whole[0].0, whole[0].1), (&alone[0].0, alone[0].1));
        assert_eq!((whole[0].1, whole[0].3.len()), (Level::Info, 1));
    }

    #[test]
    fn groups_of_exceptions_say_each_of_them() {
        let said = both(
            "  + Exception Group Traceback (most recent call last):\n  |   File \"/app/a.py\", line 5, in <module>\n  | ExceptionGroup: pack (2 sub-exceptions)\n  +-+---------------- 1 ----------------\n    | ValueError: no weight\n    +---------------- 2 ----------------\n    | KeyError: 'city'\n    +------------------------------------",
        );
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(
            said[0].0,
            "ExceptionGroup: pack ({0} sub-exceptions) Caused by: ValueError: no weight Caused by: KeyError: 'city'"
        );
    }

    #[test]
    fn a_reason_that_never_came_is_told_by_the_last_place() {
        let said = log(&TRACE.map(|l| (Level::Error, l))[..3]);
        assert_eq!(said.len(), 1);
        assert_eq!(
            said[0].0,
            "Traceback (most recent call last): File \"/app/orders.py\", line {0}, in pack"
        );
    }
}
