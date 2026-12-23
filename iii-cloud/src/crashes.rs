//! The crashes that say no level, as far as logs were looked through for them. iii cloud has one store for the lines
//! of everybody, and goes through a whole window for each word it is asked for: so no part of a log is looked
//! through twice. What was found is kept here, in memory only, and goes with the sign-in.

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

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
}

impl Look {
    pub fn holds(&self, line: &Line) -> bool {
        self.window.holds(line.at) && (self.worker.is_none() || self.worker == line.worker)
    }
}

/// How often iii cloud counted the lines of a window.
struct Count {
    asked: String,
    window: Window,
    total: u64,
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
        sheet.lines.retain(|l| !window.holds(l.at));
        for part in minus(vec![window], gaps) {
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
        for gap in gaps.iter().filter(|g| !g.is_empty()) {
            let stop = stop.clone().unwrap_or_else(|| Stop::lines(gap.to));
            let again = (!stop.full()).then(|| Instant::now() + REST);
            sheet.left.push((*gap, stop, again));
        }
        sheet
            .lines
            .extend(lines.into_iter().filter(|l| window.holds(l.at)));
        group::in_order(&mut sheet.lines);
        sheet.trim();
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
        let size = |l: &Look| l.lines.iter().map(|l| l.text.len()).sum::<usize>();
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

    /// iii cloud's count of a window, when it told it for the same one less than `near` ago; or that of its first part,
    /// and what is left to count.
    pub fn counted(&self, asked: &str, window: Window, near: i64) -> Option<(u64, Window)> {
        let count = self.counts.iter().find(|c| c.asked == asked)?;
        let same = |a: i64, b: i64| (a - b).abs() <= near;
        let known = count.window;
        let left = Window {
            from: known.to,
            to: match same(known.from, window.from) && same(known.to, window.to) {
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
            });
            book.count(format!("{n}"), w(0, 10), 5);
        }
        assert!(book.sheets.len() <= SHEETS && book.counts.len() <= SHEETS);
        let look = |n: i64| Look {
            environment: "e".into(),
            window: w(n, n + 1),
            worker: None,
            lines: vec![mega(n)],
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
