//! The crashes that say no level, as far as logs were looked through for them. iii cloud has one store for the lines
//! of everybody, and goes through a whole window for each word it is asked for: so no part of a log is looked
//! through twice. What was found is kept here, in memory only, and goes with the sign-in.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use crate::fold::crash;
use crate::fold::entry::Line;
use crate::fold::group::{self, Window};
use crate::said::Stop;

/// Lines and bytes kept of one word's crashes, and bytes of all of them together.
pub const LINES: usize = 10_000;
pub const BYTES: usize = 8 << 20;
const ALL: usize = 24 << 20;
/// Words kept, each of an environment; and short reads around single lines, of all of them.
const SHEETS: usize = 60;
const LOOKS: usize = 600;
const LOOKED: usize = 8 << 20;
/// Parts of a log known of one word, read or not, that don't touch each other: the oldest go, and are asked for again.
const PARTS: usize = 300;
/// A line reaches iii cloud's log this long after it was written, at most: what was read of a moment just past is
/// read again.
pub const LATE: i64 = 10_000_000_000;
/// What iii cloud didn't answer isn't asked for again before this.
pub const REST: Duration = Duration::from_secs(60);

/// A word looked for in an environment's log: in all of it, or in one worker's lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub environment: String,
    pub worker: Option<String>,
    pub word: &'static str,
}

/// What is known of one word.
#[derive(Default)]
struct Sheet {
    /// Looked through, oldest first and apart from each other.
    read: Vec<Window>,
    /// Looked through, but a line of it may still come.
    edge: Option<Window>,
    /// Asked for, and not read: why, and since when it may be asked for again. Never, where there is too much.
    left: Vec<(Window, Stop, Option<Instant>)>,
    /// The crashes, oldest first, as they were written but for their secrets.
    lines: Vec<Line>,
    used: u64,
}

/// A few seconds of a log read whole, around a line that says a part of what happened.
#[derive(Clone)]
pub struct Look {
    pub environment: String,
    pub window: Window,
    pub worker: Option<String>,
    /// The lines of the crashes in it, raised.
    pub lines: Vec<Line>,
    /// Each of its lines that a search finds, a crash or not, by when it was written, its worker and its text: one that
    /// isn't among them came to the log after this was read.
    pub seen: HashSet<(i64, u64)>,
    /// When it was read.
    pub read: i64,
}

impl Look {
    /// The line was read with those around it: what it is was told by them.
    pub fn holds(&self, line: &Line) -> bool {
        self.window.holds(line.at)
            && (self.worker.is_none() || self.worker == line.worker)
            && (crash::word(&line.text).is_none() || self.seen.contains(&told_by(line)))
    }

    pub fn seen(lines: &[Line]) -> HashSet<(i64, u64)> {
        let found = lines.iter().filter(|l| crash::word(&l.text).is_some());
        found.map(told_by).collect()
    }
}

/// When a line was written, and its worker and text in short. Two may be of one moment, and two workers may say the same.
fn told_by(line: &Line) -> (i64, u64) {
    let mut said = DefaultHasher::new();
    (&line.worker, &line.text).hash(&mut said);
    (line.at, said.finish())
}

/// How often iii cloud counted the lines of a window.
struct Count {
    asked: String,
    window: Window,
    total: u64,
    when: Instant,
}

#[derive(Default)]
pub struct Book {
    sheets: Vec<(Key, Sheet)>,
    looks: Vec<Look>,
    counts: Vec<Count>,
    /// One call at a time looks through an environment: the next one finds what it found.
    turns: HashMap<String, Weak<tokio::sync::Mutex<()>>>,
    /// iii cloud was slow, or refused: nothing is looked for until then.
    rest: Option<Instant>,
    uses: u64,
    /// How many times a person signed out: what a call of the one before finds is no longer kept.
    pub signed: u64,
}

/// `windows` without the parts that `less` covers.
pub fn minus<'a>(
    mut windows: Vec<Window>,
    less: impl IntoIterator<Item = &'a Window>,
) -> Vec<Window> {
    for gone in less {
        windows = windows
            .into_iter()
            .flat_map(|w| {
                let before = Window {
                    from: w.from,
                    to: w.to.min(gone.from),
                };
                let after = Window {
                    from: w.from.max(gone.to),
                    to: w.to,
                };
                match gone.from < w.to && w.from < gone.to {
                    true => [before, after],
                    false => [w, Window { from: 0, to: 0 }],
                }
            })
            .filter(|w| !w.is_empty())
            .collect();
    }
    windows
}

/// Adds a window to `all`, which stay apart and in order.
fn add(all: &mut Vec<Window>, mut one: Window) {
    if one.is_empty() {
        return;
    }
    all.retain(|w| {
        let apart = w.to < one.from || one.to < w.from;
        if !apart {
            one = Window {
                from: one.from.min(w.from),
                to: one.to.max(w.to),
            };
        }
        apart
    });
    let at = all.partition_point(|w| w.from < one.from);
    all.insert(at, one);
}

impl Key {
    /// What is known by the other is known by this one: that of all workers is each one's too.
    fn has(&self, other: &Key) -> bool {
        self.environment == other.environment
            && self.word == other.word
            && (other.worker.is_none() || self.worker == other.worker)
    }
}

impl Book {
    fn sheets(&self, key: &Key) -> impl Iterator<Item = &Sheet> {
        let sheets = self.sheets.iter().filter(|(k, _)| key.has(k));
        sheets.map(|(_, sheet)| sheet)
    }

    /// Everything goes: another person may sign in.
    pub fn forget(&mut self) {
        *self = Book {
            turns: std::mem::take(&mut self.turns),
            signed: self.signed + 1,
            ..Book::default()
        };
    }

    pub fn turn(&mut self, environment: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.turns.retain(|_, turn| turn.strong_count() > 0);
        if let Some(turn) = self.turns.get(environment).and_then(Weak::upgrade) {
            return turn;
        }
        let turn = Arc::default();
        let kept = Arc::downgrade(&turn);
        self.turns.insert(environment.to_owned(), kept);
        turn
    }

    pub fn rests(&self, now: Instant) -> bool {
        self.rest.is_some_and(|until| now < until)
    }

    pub fn rest(&mut self, now: Instant) {
        self.rest = Some(now + REST);
    }

    /// The parts of `window` that were never read, the newest first.
    pub fn unread(&self, key: &Key, window: Window) -> Vec<Window> {
        let mut parts = vec![window];
        for sheet in self.sheets(key) {
            parts = minus(parts, sheet.read.iter().chain(&sheet.edge));
        }
        parts.sort_by_key(|w| std::cmp::Reverse(w.to));
        parts
    }

    /// Those of them to ask for now.
    pub fn missing(&self, key: &Key, window: Window, now: Instant) -> Vec<Window> {
        let mut parts = vec![window];
        for sheet in self.sheets(key) {
            let waits = |until: &Option<Instant>| until.is_none_or(|until| now < until);
            let left = sheet.left.iter().filter(|(_, _, until)| waits(until));
            parts = minus(parts, sheet.read.iter().chain(left.map(|(w, _, _)| w)));
        }
        parts.sort_by_key(|w| std::cmp::Reverse(w.to));
        parts
    }

    /// Why a part of `window` wasn't read, when it was asked for.
    pub fn stopped(&self, key: &Key, window: Window) -> Option<Stop> {
        let meets = |w: &Window| w.from < window.to && window.from < w.to;
        let left = self.sheets(key).flat_map(|sheet| &sheet.left);
        let left = left.filter(|(w, _, _)| meets(w));
        left.max_by_key(|(w, _, _)| w.to)
            .map(|(_, stop, _)| stop.clone())
    }

    /// `window` was looked through at `now` (nanoseconds since 1970), but for `gaps`: `lines` are the crashes in it.
    pub fn note(
        &mut self,
        key: &Key,
        window: Window,
        lines: Vec<Line>,
        gaps: &[Window],
        stop: Option<Stop>,
        now: i64,
    ) {
        self.uses += 1;
        let used = self.uses;
        let at = match self.sheets.iter().position(|(k, _)| k == key) {
            Some(at) => at,
            None => {
                self.sheets.push((key.clone(), Sheet::default()));
                self.sheets.len() - 1
            }
        };
        let sheet = &mut self.sheets[at].1;
        sheet.used = used;
        let closed = window.to.min(now - LATE).max(window.from);
        let parts = minus(vec![window], gaps);
        // What was known of a part that wasn't answered now stays known.
        let again = |l: &Line| parts.iter().any(|p| p.holds(l.at));
        sheet.lines.retain(|l| !again(l));
        for part in parts.iter().copied() {
            add(
                &mut sheet.read,
                Window {
                    to: part.to.min(closed),
                    ..part
                },
            );
            if part.to > closed {
                let edge = Window {
                    from: part.from.max(closed),
                    ..part
                };
                let before = sheet.edge.filter(|e| e.to == edge.from).map(|e| e.from);
                let from = before.unwrap_or(edge.from);
                let late = (now - LATE).clamp(from, edge.from);
                add(&mut sheet.read, Window { from, to: late });
                sheet.edge = Some(Window { from: late, ..edge });
            }
        }
        let known: Vec<Window> = sheet.read.iter().chain(&sheet.edge).copied().collect();
        sheet.left = std::mem::take(&mut sheet.left)
            .into_iter()
            .flat_map(|(w, stop, until)| {
                let left = minus(vec![w], known.iter().chain(gaps));
                left.into_iter().map(move |w| (w, stop.clone(), until))
            })
            .collect();
        for gap in gaps {
            let stop = stop.clone().unwrap_or_else(|| Stop::lines(gap.to));
            let later = (!stop.full()).then(|| Instant::now() + REST);
            let left = minus(vec![*gap], &sheet.read).into_iter();
            sheet
                .left
                .extend(left.map(|gap| (gap, stop.clone(), later)));
        }
        let told = |l: &Line| {
            let same = |k: &Line| k.at == l.at && k.worker == l.worker && k.text == l.text;
            sheet.lines.iter().any(same)
        };
        let mut lines = lines;
        lines.retain(|l| window.holds(l.at) && (again(l) || !told(l)));
        sheet.lines.append(&mut lines);
        group::in_order(&mut sheet.lines);
        sheet.trim();
        let over = sheet.read.len().saturating_sub(PARTS);
        if let Some(gone) = sheet.read.drain(..over).next_back() {
            sheet.lines.retain(|l| l.at >= gone.to);
        }
        sheet.left.drain(..sheet.left.len().saturating_sub(PARTS));
        self.trim(at);
    }

    /// The crashes with the word in `window`, oldest first.
    pub fn lines(&mut self, key: &Key, window: Window) -> Vec<Line> {
        self.uses += 1;
        let used = self.uses;
        let mut lines: Vec<Line> = Vec::new();
        // Where both were read, a line is in both.
        let mut read: Vec<Window> = Vec::new();
        for (_, sheet) in self.sheets.iter_mut().filter(|(k, _)| key.has(k)) {
            sheet.used = used;
            let ours = |l: &&Line| {
                (key.worker.is_none() || key.worker == l.worker)
                    && window.holds(l.at)
                    && !read.iter().any(|w| w.holds(l.at))
            };
            lines.extend(sheet.lines.iter().filter(ours).cloned());
            read.extend(sheet.read.iter().chain(&sheet.edge));
        }
        group::in_order(&mut lines);
        lines
    }

    pub fn look(&mut self, look: Look) {
        let size =
            |l: &Look| l.lines.iter().map(|l| l.text.len()).sum::<usize>() + 24 * l.seen.len();
        self.looks.push(look);
        let mut bytes = 0;
        let newest = self.looks.iter().rev().take(LOOKS);
        let fit = newest.take_while(|l| {
            bytes += size(l);
            bytes <= LOOKED
        });
        let over = self.looks.len() - fit.count();
        self.looks.drain(..over);
    }

    pub fn looks(&self, environment: &str, window: Window) -> Vec<Look> {
        let meets = |w: Window| w.from < window.to && window.from < w.to;
        let looks = self.looks.iter();
        looks
            .filter(|l| l.environment == environment && meets(l.window))
            .cloned()
            .collect()
    }

    /// iii cloud's count of a window, when it told it for the same one, at most `near` apart, less than `near` ago; or
    /// that of its first part, and what is left to count.
    pub fn counted(&self, asked: &str, window: Window, near: i64) -> Option<(u64, Window)> {
        let count = self.counts.iter().find(|c| c.asked == asked)?;
        let same = |a: i64, b: i64| (a - b).abs() <= near;
        let known = count.window;
        // Lines come late: what was counted of a time that is over is counted again too.
        let fresh = count.when.elapsed().as_nanos() < near.unsigned_abs().into();
        let left = Window {
            from: known.to,
            to: match fresh && same(known.from, window.from) && same(known.to, window.to) {
                true => known.to,
                false if known.from == window.from && known.to < window.to => window.to,
                false => return None,
            },
        };
        Some((count.total, left))
    }

    pub fn count(&mut self, asked: String, window: Window, total: u64) {
        self.counts.retain(|c| c.asked != asked);
        self.counts.push(Count {
            asked,
            window,
            total,
            when: Instant::now(),
        });
        let over = self.counts.len().saturating_sub(SHEETS);
        self.counts.drain(..over);
    }

    /// The word used last stays, whatever its size; those not used for the longest go first.
    fn trim(&mut self, keep: usize) {
        let kept = self.sheets[keep].0.clone();
        let size = |s: &Sheet| s.lines.iter().map(|l| l.text.len()).sum::<usize>();
        let mut all: usize = self.sheets.iter().map(|(_, s)| size(s)).sum();
        while self.sheets.len() > SHEETS || all > ALL {
            let others = self.sheets.iter().enumerate();
            let oldest = others
                .filter(|(_, (k, _))| *k != kept)
                .min_by_key(|(_, (_, s))| s.used)
                .map(|(at, _)| at);
            let Some(at) = oldest else { break };
            all -= size(&self.sheets.remove(at).1);
        }
    }
}

impl Sheet {
    /// The oldest lines go when there are too many: what they were in is no longer read.
    fn trim(&mut self) {
        let mut bytes = 0;
        let over = |l: &Line| {
            bytes += l.text.len();
            bytes > BYTES
        };
        let long = self.lines.iter().rev().take(LINES).position(over);
        let kept = long.unwrap_or(LINES);
        let Some(last) = self.lines.len().checked_sub(kept + 1) else {
            return;
        };
        let edge = self.lines[last].at + 1;
        self.lines.retain(|l| l.at >= edge);
        let gone = Window {
            from: i64::MIN,
            to: edge,
        };
        let from = self.read.first().map_or(edge, |w| w.from);
        self.read = minus(std::mem::take(&mut self.read), [&gone]);
        self.left
            .push((Window { from, to: edge }, Stop::lines(edge), None));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fold::entry::Level;

    const SECOND: i64 = 1_000_000_000;

    fn w(from: i64, to: i64) -> Window {
        Window {
            from: from * SECOND,
            to: to * SECOND,
        }
    }

    fn key(word: &'static str) -> Key {
        Key {
            environment: "e".into(),
            worker: None,
            word,
        }
    }

    fn line(at: i64, text: String) -> Line {
        Line {
            at: at * SECOND,
            source: "worker".into(),
            worker: Some("courier".into()),
            group: None,
            deployment: None,
            level: Level::Info,
            raised: false,
            text,
            trace: None,
        }
    }

    fn whole(windows: Vec<Window>) -> Vec<(i64, i64)> {
        windows
            .iter()
            .map(|w| (w.from / SECOND, w.to / SECOND))
            .collect()
    }

    #[test]
    fn no_part_of_a_log_is_missing_twice() {
        let mut book = Book::default();
        let (now, key) = (Instant::now(), key("Error"));
        assert_eq!(whole(book.missing(&key, w(0, 100), now)), [(0, 100)]);
        book.note(
            &key,
            w(100, 200),
            vec![line(150, "a".into())],
            &[],
            None,
            1_000 * SECOND,
        );
        assert!(book.missing(&key, w(100, 200), now).is_empty());
        assert_eq!(
            whole(book.missing(&key, w(50, 300), now)),
            [(200, 300), (50, 100)]
        );
        // Two that touch are one, and another word's are its own.
        book.note(
            &key,
            w(0, 100),
            vec![line(50, "b".into())],
            &[],
            None,
            1_000 * SECOND,
        );
        assert!(book.missing(&key, w(0, 200), now).is_empty());
        let other = Key {
            word: "panic",
            ..key.clone()
        };
        assert_eq!(whole(book.missing(&other, w(0, 200), now)), [(0, 200)]);
        let texts = |lines: Vec<Line>| lines.into_iter().map(|l| l.text).collect::<Vec<_>>();
        assert_eq!(texts(book.lines(&key, w(0, 200))), ["b", "a"]);
        assert_eq!(texts(book.lines(&key, w(100, 200))), ["a"]);
        // What is known of all workers is known of one, and not the other way round.
        let one = Key {
            worker: Some("courier".into()),
            ..key.clone()
        };
        assert!(book.missing(&one, w(0, 200), now).is_empty());
        book.note(
            &one,
            w(150, 300),
            vec![line(150, "a".into()), line(250, "c".into())],
            &[],
            None,
            1_000 * SECOND,
        );
        assert!(book.unread(&one, w(0, 300)).is_empty());
        assert_eq!(texts(book.lines(&one, w(0, 300))), ["b", "a", "c"]);
        assert_eq!(whole(book.unread(&key, w(0, 300))), [(200, 300)]);
        let other = Key {
            worker: Some("support".into()),
            ..key.clone()
        };
        assert!(book.lines(&other, w(0, 300)).is_empty());
        // The person signed out.
        book.forget();
        assert_eq!(whole(book.missing(&key, w(0, 200), now)), [(0, 200)]);
        assert!(book.lines(&key, w(0, 200)).is_empty());
    }

    /// What was read with the lines around it is told by them, a crash or not; what came later isn't.
    #[test]
    fn a_line_that_came_after_its_time_was_read_was_not_read() {
        let lines = [
            line(5, "TypeError: no van".into()),
            line(6, "Retrying after a TypeError".into()),
        ];
        let look = Look {
            environment: "e".into(),
            window: w(0, 10),
            worker: Some("courier".into()),
            lines: vec![],
            seen: Look::seen(&lines),
            read: 10 * SECOND,
        };
        assert!(lines.iter().all(|l| look.holds(l)));
        assert!(!look.holds(&line(7, "TypeError: no van".into())));
        // Nor another one of the same moment.
        assert!(!look.holds(&line(5, "RangeError: too much ink".into())));
        // No search finds this one: that it wasn't read isn't known.
        assert!(look.holds(&line(7, "the van is late".into())));
        assert!(!look.holds(&line(11, "the van is late".into())));
        let other = Line {
            worker: Some("support".into()),
            ..lines[0].clone()
        };
        assert!(!look.holds(&other));
        // Nor where all of them were read.
        let all = Look {
            worker: None,
            ..look
        };
        assert!(all.holds(&lines[0]) && !all.holds(&other));
    }

    /// The same minute asked for again and again: its count is only so old, for lines that came late to it.
    #[test]
    fn a_count_is_only_so_old_whatever_time_it_is_of() {
        let mut book = Book::default();
        book.count("a".into(), w(0, 60), 7);
        let counted = |near| book.counted("a", w(0, 60), near);
        assert_eq!(counted(60 * SECOND), Some((7, w(60, 60))));
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(counted(1_000_000), None);
    }

    /// A part of a line each: the oldest are forgotten with what was in them, and asked for again.
    #[test]
    fn the_parts_known_of_a_log_are_only_so_many() {
        let mut book = Book::default();
        let key = key("Error");
        let parts = PARTS as i64;
        for n in 0..parts + 5 {
            let part = w(n * 10, n * 10 + 6);
            let gap = w(n * 10 + 4, n * 10 + 6);
            let lines = vec![line(n * 10 + 1, format!("{n}"))];
            book.note(&key, part, lines, &[gap], None, 1_000_000 * SECOND);
        }
        let sheet = &book.sheets[0].1;
        assert_eq!((sheet.read.len(), sheet.left.len()), (PARTS, PARTS));
        let all = w(0, parts * 10 + 50);
        assert_eq!(book.unread(&key, all).last(), Some(&w(0, 50)));
        let missing = book.missing(&key, all, Instant::now());
        assert_eq!(missing.last(), Some(&w(0, 50)));
        let lines = book.lines(&key, all);
        assert_eq!((lines.len(), lines[0].text.as_str()), (PARTS, "5"));
    }

    #[test]
    fn the_last_seconds_are_read_again_and_no_line_is_told_twice() {
        let mut book = Book::default();
        let (now, key) = (Instant::now(), key("Error"));
        book.note(
            &key,
            w(0, 100),
            vec![line(95, "a".into())],
            &[],
            None,
            100 * SECOND,
        );
        // Read, though a line of its end may still come.
        assert!(book.unread(&key, w(0, 100)).is_empty());
        assert_eq!(whole(book.missing(&key, w(0, 160), now)), [(90, 160)]);
        let late = vec![line(94, "b".into()), line(95, "a".into())];
        book.note(&key, w(90, 160), late, &[], None, 200 * SECOND);
        assert_eq!(book.lines(&key, w(0, 200)).len(), 2);
        // Read in two parts, both of them just past.
        book.note(&key, w(160, 295), vec![], &[], None, 300 * SECOND);
        book.note(&key, w(295, 300), vec![], &[], None, 300 * SECOND);
        assert!(book.unread(&key, w(0, 300)).is_empty());
        assert_eq!(whole(book.missing(&key, w(0, 300), now)), [(290, 300)]);
        assert!(book.missing(&key, w(0, 160), now).is_empty());
    }

    #[test]
    fn what_was_not_answered_waits_and_what_is_too_much_is_not_asked_again() {
        let mut book = Book::default();
        let (now, key) = (Instant::now(), key("Error"));
        let failed = Stop::late(100 * SECOND);
        book.note(
            &key,
            w(0, 200),
            vec![],
            &[w(0, 100)],
            Some(failed),
            1_000 * SECOND,
        );
        assert!(book.missing(&key, w(0, 200), now).is_empty());
        assert_eq!(whole(book.unread(&key, w(0, 200))), [(0, 100)]);
        assert!(!book.stopped(&key, w(0, 200)).unwrap().full());
        assert!(book.stopped(&key, w(100, 200)).is_none());
        let later = now + 2 * REST;
        assert_eq!(whole(book.missing(&key, w(0, 200), later)), [(0, 100)]);
        // It was answered then: nothing of it is left.
        book.note(&key, w(0, 100), vec![], &[], None, 1_000 * SECOND);
        assert!(book.unread(&key, w(0, 200)).is_empty());
        assert!(book.stopped(&key, w(0, 200)).is_none());
        let full = Stop::lines(300 * SECOND);
        book.note(
            &key,
            w(200, 400),
            vec![],
            &[w(200, 300)],
            Some(full),
            1_000 * SECOND,
        );
        assert!(book.missing(&key, w(0, 400), later).is_empty());
        assert_eq!(whole(book.unread(&key, w(0, 400))), [(200, 300)]);
        // iii cloud was slow: nothing is asked for a while.
        assert!(!book.rests(now));
        book.rest(now);
        assert!(book.rests(now) && !book.rests(later));
    }

    /// Read again and not answered: what was known of it stays, and is told once.
    #[test]
    fn a_reading_that_fails_forgets_nothing() {
        let mut book = Book::default();
        let (now, key) = (1_000 * SECOND, key("Error"));
        let texts = |lines: Vec<Line>| lines.into_iter().map(|l| l.text).collect::<Vec<_>>();
        let a = || line(150, "a".into());
        book.note(&key, w(100, 200), vec![a()], &[], None, now);
        let failed = || Some(Stop::late(300 * SECOND));
        book.note(&key, w(0, 300), vec![], &[w(0, 300)], failed(), now);
        assert_eq!(texts(book.lines(&key, w(0, 300))), ["a"]);
        assert_eq!(whole(book.unread(&key, w(0, 300))), [(200, 300), (0, 100)]);
        // What is known isn't told as what couldn't be read.
        assert!(book.stopped(&key, w(100, 200)).is_none());
        assert!(book.stopped(&key, w(0, 200)).is_some());
        // Half of it is answered: what is there now is what was read there, and a line of the rest is told once.
        let found = vec![a(), line(160, "b".into()), line(250, "c".into())];
        book.note(&key, w(0, 300), found, &[w(0, 155)], failed(), now);
        assert_eq!(texts(book.lines(&key, w(0, 300))), ["a", "b", "c"]);
        book.note(&key, w(0, 300), vec![], &[w(0, 155)], failed(), now);
        assert_eq!(texts(book.lines(&key, w(0, 300))), ["a"]);
    }

    /// The times of a log are of today, far from where numbers begin.
    #[test]
    fn what_is_too_much_is_forgotten_at_any_time() {
        const TODAY: i64 = 1_766_484_303;
        let mut book = Book::default();
        let key = key("Error");
        let many = LINES as i64 + 500;
        let lines = (0..many).map(|n| line(TODAY + n, "a".into())).collect();
        let all = w(TODAY, TODAY + many);
        book.note(&key, all, lines, &[], None, i64::MAX);
        assert_eq!(book.lines(&key, all).len(), LINES);
        assert_eq!(whole(book.unread(&key, all)), [(TODAY, TODAY + 499)]);
        let read = &book.sheets[0].1.read;
        assert_eq!((read.len(), read[0].to), (1, all.to), "{read:?}");
    }

    #[test]
    fn it_holds_no_more_than_it_may() {
        let mut book = Book::default();
        let now = Instant::now();
        // More lines than are kept of one word: the newest, and the rest is unread.
        let many = (0..LINES as i64 + 500)
            .map(|n| line(n, "a".into()))
            .collect();
        let all = w(0, LINES as i64 + 500);
        book.note(&key("Error"), all, many, &[], None, i64::MAX);
        assert_eq!(book.lines(&key("Error"), all).len(), LINES);
        assert_eq!(whole(book.unread(&key("Error"), all)), [(0, 499)]);
        assert!(book.missing(&key("Error"), all, now).is_empty());
        // More bytes than are kept of all: those not used for the longest go.
        let mega = |n: i64| line(n, "a".repeat(1 << 20));
        for n in 0..6 {
            let key = Key {
                environment: format!("e{n}"),
                ..key("Error")
            };
            book.note(
                &key,
                w(0, 10),
                (0..7).map(mega).collect(),
                &[],
                None,
                i64::MAX,
            );
        }
        let size: usize = book
            .sheets
            .iter()
            .flat_map(|(_, s)| &s.lines)
            .map(|l| l.text.len())
            .sum();
        assert!(size <= ALL, "{size}");
        assert_eq!(book.sheets.last().unwrap().0.environment, "e5");
        for n in 0..200 {
            let key = Key {
                environment: format!("f{n}"),
                ..key("Error")
            };
            book.note(&key, w(0, 10), vec![], &[], None, i64::MAX);
            book.look(Look {
                environment: "e".into(),
                window: w(n, n + 1),
                worker: None,
                lines: vec![],
                seen: HashSet::new(),
                read: 0,
            });
            book.count(format!("{n}"), w(0, 10), 5);
        }
        assert!(book.sheets.len() <= SHEETS && book.counts.len() <= SHEETS);
        let look = |n: i64| Look {
            environment: "e".into(),
            window: w(n, n + 1),
            worker: None,
            lines: vec![mega(n)],
            seen: HashSet::new(),
            read: 0,
        };
        (0..20).for_each(|n| book.look(look(n)));
        let looks: Vec<Window> = book.looks.iter().map(|l| l.window).collect();
        assert_eq!((looks.len(), looks[0]), (LOOKED >> 20, w(12, 13)));
        let counted = |window| {
            let counted = book.counted("199", window, SECOND);
            counted.map(|(total, left)| (total, left.from / SECOND, left.len() / SECOND))
        };
        assert_eq!(counted(w(0, 10)), Some((5, 10, 0)));
        assert_eq!(counted(w(1, 11)), Some((5, 10, 0)));
        assert_eq!(counted(w(0, 12)), Some((5, 10, 2)));
        assert_eq!((counted(w(3, 13)), counted(w(0, 7))), (None, None));
    }
}
