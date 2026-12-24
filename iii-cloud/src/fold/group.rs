//! Entries into groups: one sentence, how often it was said, when, and what stood in its places.

use std::collections::HashMap;
use std::time::Instant;

use sha2::{Digest, Sha256};

use super::entry::{Entry, Level, Line, entries_until};
use super::keys::{About, about};
use super::sentence::{Kind, MARK, VALUE, sentence};
use super::words;

/// Counts across the window.
pub const BUCKETS: usize = 24;
/// The commonest values told of one place in a sentence.
const TOP: usize = 5;
/// Different values of a place kept to be compared: one with more tells nothing by a new one.
const KEPT: usize = 2_000;
/// Values never seen before, told of one place: more of them are no news.
const NEW: usize = 5;

/// From (included) to (excluded), in nanoseconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub from: i64,
    pub to: i64,
}

impl Window {
    pub fn holds(&self, at: i64) -> bool {
        self.from <= at && at < self.to
    }

    pub fn len(&self) -> i64 {
        self.to.saturating_sub(self.from).max(0)
    }

    pub fn is_empty(&self) -> bool {
        self.to <= self.from
    }

    /// Which of the counts across it a time is in.
    pub fn bucket(&self, at: i64) -> usize {
        let since = i128::from(at) - i128::from(self.from);
        let part = since * BUCKETS as i128 / i128::from(self.len().max(1));
        usize::try_from(part).unwrap_or(0).min(BUCKETS - 1)
    }
}

pub struct Group {
    pub id: String,
    pub template: String,
    pub source: String,
    pub worker: Option<String>,
    pub level: Level,
    /// Some of them are a crash that iii cloud gave no level.
    pub raised: bool,
    /// The level is the one the line writes itself: iii cloud keeps it as `info`.
    pub own: bool,
    pub count: u64,
    /// Of those, the ones `since` said yes to.
    pub since: u64,
    pub first: i64,
    pub last: i64,
    pub buckets: [u64; BUCKETS],
    pub places: Vec<Place>,
    /// The newest entry, among those given.
    pub sample: usize,
}

/// What stood in one place of the sentence.
pub struct Place {
    pub kind: Kind,
    /// The commonest, with how often: ties in the order of the text.
    pub values: Vec<(String, u64)>,
    pub distinct: u64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Every one of its texts, with how often, and how often `since` said yes; none when there
    /// were too many.
    all: HashMap<String, [u64; 2]>,
}

#[derive(Default)]
struct Seen {
    kinds: Vec<Kind>,
    values: HashMap<String, [u64; 2]>,
    min: Option<f64>,
    max: Option<f64>,
    /// A value that is no number was seen.
    unnumbered: bool,
}

/// The id of a sentence: the same words from the same worker, always the same.
pub fn id(source: &str, worker: Option<&str>, level: Level, template: &str) -> String {
    let mut hash = Sha256::new();
    for part in [source, worker.unwrap_or(""), level.as_str(), template] {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    hex::encode(&hash.finalize()[..8])
}

/// The id of one entry's sentence.
pub fn id_of(line: &Line, entry: &Entry) -> String {
    id_as(line, entry, &entry.sentence.template)
}

/// The id it would have, had nothing said what caused it.
pub fn id_alone(line: &Line, entry: &Entry) -> String {
    let said = &entry.sentence.template;
    let alone = said
        .split_once(" Caused by: ")
        .map_or(said.as_str(), |(what, _)| what);
    id_as(line, entry, alone)
}

fn id_as(line: &Line, entry: &Entry, template: &str) -> String {
    let worker = line.worker.as_deref();
    if entry.level == line.level {
        return id(&line.source, worker, entry.level, template);
    }
    // One whose level iii cloud reads is another: it isn't found as this one is.
    id(
        &line.source,
        worker,
        entry.level,
        &format!("{template}\0own"),
    )
}

/// Lines in the order they were written. Lines of the same moment stay as they were given.
pub fn in_order(lines: &mut [Line]) {
    lines.sort_by_key(|l| l.at);
}

/// The entries of `lines` (oldest first) that begin inside `window`, as groups in no order.
/// `loose` as in `entries`; `since` tells the lines counted apart too.
pub fn groups(
    lines: &[Line],
    window: Window,
    loose: bool,
    since: impl Fn(&Line) -> bool,
) -> (Vec<Entry>, Vec<Group>) {
    let (entries, groups, _) = groups_until(lines, window, loose, true, since, None);
    (entries, groups)
}

/// `groups`, of the newest entries that are read by `until`; with the time of the oldest of them
/// when they are not all. `whole`: no line of the window is missing. Where one may be, what only goes on with another
/// (`Caused by: …`) is told by none: its beginning is there, unread.
pub fn groups_until(
    lines: &[Line],
    window: Window,
    loose: bool,
    whole: bool,
    since: impl Fn(&Line) -> bool,
    until: Option<Instant>,
) -> (Vec<Entry>, Vec<Group>, Option<i64>) {
    let (entries, cut) = entries_until(lines, loose, until);
    let mut found: HashMap<(&str, &str, Level, bool, &str), usize> = HashMap::new();
    let mut groups: Vec<(Group, Vec<Seen>)> = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let line = &lines[entry.line];
        if !window.holds(line.at) || entry.orphan && !whole {
            continue;
        }
        let template = entry.sentence.template.as_str();
        let own = entry.level != line.level;
        let key = (
            line.source.as_str(),
            line.worker.as_deref().unwrap_or(""),
            entry.level,
            own,
            template,
        );
        let at = *found.entry(key).or_insert_with(|| {
            groups.push((
                Group {
                    id: id_of(line, entry),
                    template: template.to_string(),
                    source: line.source.clone(),
                    worker: line.worker.clone(),
                    level: entry.level,
                    raised: false,
                    own,
                    count: 0,
                    since: 0,
                    first: line.at,
                    last: line.at,
                    buckets: [0; BUCKETS],
                    places: Vec::new(),
                    sample: index,
                },
                entry
                    .sentence
                    .holes
                    .iter()
                    .map(|_| Seen::default())
                    .collect(),
            ));
            groups.len() - 1
        });
        let (group, places) = &mut groups[at];
        let new = u64::from(since(line));
        group.count += 1;
        group.raised |= line.raised;
        group.since += new;
        group.first = group.first.min(line.at);
        if line.at >= group.last {
            group.last = line.at;
            group.sample = index;
        }
        group.buckets[window.bucket(line.at)] += 1;
        for (place, hole) in places.iter_mut().zip(&entry.sentence.holes) {
            if !place.kinds.contains(&hole.kind) {
                place.kinds.push(hole.kind);
            }
            match place.values.get_mut(hole.value.as_str()) {
                Some(n) => *n = [n[0] + 1, n[1] + new],
                None => {
                    place.values.insert(hole.value.clone(), [1, new]);
                }
            }
            match hole.n {
                Some(n) => {
                    place.min = Some(place.min.map_or(n, |m| m.min(n)));
                    place.max = Some(place.max.map_or(n, |m| m.max(n)));
                }
                None => place.unnumbered = true,
            }
        }
    }
    let groups = groups
        .into_iter()
        .map(|(mut group, places)| {
            group.places = places.into_iter().map(Seen::told).collect();
            group
        })
        .collect();
    (entries, groups, cut)
}

impl Seen {
    fn told(self) -> Place {
        let kind = match self.kinds.as_slice() {
            [one] => *one,
            // `57` here and `8f14e45fceea` there: ids.
            many if many.iter().all(|k| matches!(k, Kind::Id | Kind::Number)) => Kind::Id,
            _ => Kind::Text,
        };
        let measured =
            matches!(kind, Kind::Number | Kind::Duration | Kind::Size) && !self.unnumbered;
        let distinct = self.values.len() as u64;
        let mut values: Vec<(&String, u64)> = self.values.iter().map(|(v, n)| (v, n[0])).collect();
        values.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        values.truncate(TOP);
        debug_assert!(values.iter().all(|v| v.0.len() <= VALUE * 3));
        let values = values.into_iter().map(|(v, n)| (v.clone(), n)).collect();
        let all = match kind {
            Kind::Text if distinct <= KEPT as u64 => self.values,
            _ => HashMap::new(),
        };
        Place {
            kind,
            values,
            distinct,
            min: self.min.filter(|_| measured),
            max: self.max.filter(|_| measured),
            all,
        }
    }
}

impl Group {
    /// The names in the sentence's place `n` that were never there before: neither in `before`, the
    /// same sentence in an earlier window, nor in this one's own lines that `since` said no to.
    /// Names of a part or of a thing (`key=STRIPE_KEY`), not of a person, and only when they are few.
    pub fn new_names(&self, n: usize, before: &Group) -> Vec<(String, u64)> {
        let (Some(now), Some(then)) = (self.places.get(n), before.places.get(n)) else {
            return Vec::new();
        };
        // One whose texts were too many to be kept says nothing.
        if now.all.values().all(|n| n[1] == 0) || then.all.is_empty() || !names(&self.template, n) {
            return Vec::new();
        }
        // A url is one name whatever the ids in it.
        let name = |v: &str| sentence(v).template;
        let mut old: HashMap<String, u64> = HashMap::new();
        let within = now.all.iter().filter(|(_, n)| n[0] > n[1]);
        for (value, n) in then.all.iter().chain(within) {
            *old.entry(name(value)).or_default() += n[0] - n[1];
        }
        // Where a value hardly ever comes back, a new one is no news.
        let said: u64 = old.values().sum();
        if old.is_empty() || old.len() > 4 && old.len() as u64 * 2 > said {
            return Vec::new();
        }
        let mut new: HashMap<String, (String, u64)> = HashMap::new();
        for (value, n) in now.all.iter().filter(|(_, n)| n[1] > 0) {
            let name = name(value);
            // Ids and numbers alone name nothing.
            if old.contains_key(&name) || !name.contains(char::is_alphabetic) {
                continue;
            }
            let one = new.entry(name).or_insert_with(|| (value.clone(), 0));
            one.1 += n[1];
            if *value < one.0 {
                one.0 = value.clone();
            }
        }
        if new.len() > NEW {
            return Vec::new();
        }
        let mut new: Vec<(String, u64)> = new.into_values().collect();
        new.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        new
    }
}

/// Whether the place `n` of a sentence is where a part or a thing is named, by the words before it.
fn names(template: &str, n: usize) -> bool {
    let Some((at, _)) = template.match_indices(MARK).nth(n) else {
        return false;
    };
    let before = template[..at].trim_end_matches(['"', '\'', '`', '“', '«', '(', '[']);
    let keyed = before.ends_with(['=', ':']);
    let word = before.trim_end_matches(['=', ':', ' ']);
    let start = word
        .char_indices()
        .rev()
        .take(120)
        .take_while(|(_, c)| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'))
        .last()
        .map_or(word.len(), |(i, _)| i);
    let word = &word[start..];
    if !keyed {
        return !words::names_one(word) && !words::thing(word);
    }
    let mut path: Vec<&str> = word.split('.').collect();
    let key = path.pop().unwrap_or("");
    !matches!(about(&path, key), About::Which | About::Nothing)
}

#[cfg(test)]
mod tests {
    use rand::rngs::StdRng;
    use rand::seq::SliceRandom;
    use rand::{Rng, SeedableRng};

    use super::*;
    use crate::bounded::{alone, worked};

    /// Ids that nobody wrote as words don't make a sentence each. What is left has no digit and no
    /// odd capital, by chance: a word, as far as it can be told alone.
    #[test]
    fn random_ids_are_one_sentence() {
        let b62 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        let mut rng = StdRng::seed_from_u64(9);
        for (head, from, len, tail, most) in [
            ("session sess_", b62, 8, " opened", 25),
            ("session ", b62, 8, " opened", 200),
            ("opened sid=", b62, 8, "", 1),
            ("session ", b62, 21, " opened", 6),
            ("session ", &b62[26..], 10, " opened", 120),
            ("deployed ", "0123456789abcdef", 7, " to web", 5),
            (
                "pod courier-6b7f9c8d5f-",
                "bcdfghjklmnpqrstvwxz2456789",
                5,
                " started",
                5,
            ),
            (
                "order ",
                "ABCDEFGHJKLMNPQRSTUVWXYZ23456789",
                6,
                " packed",
                350,
            ),
        ] {
            let said: std::collections::HashSet<String> = (0..2_000)
                .map(|_| {
                    let id: String = (0..len)
                        .map(|_| char::from(*from.as_bytes().choose(&mut rng).unwrap()))
                        .collect();
                    sentence(&format!("{head}{id}{tail}")).template
                })
                .collect();
            assert!(said.len() <= most, "{head}: {} sentences", said.len());
        }
    }

    /// A failure that counts is one sentence whatever it counted, in JSON as in text.
    #[test]
    fn what_a_failure_counted_is_a_value() {
        for level in [Level::Warn, Level::Error] {
            let lines: Vec<Line> = (0..600)
                .map(|n| Line {
                    level,
                    ..line(n, format!(r#"{{"level":"error","msg":"stock short","wanted":{n},"left":"{}","job":{n}}}"#, n % 7))
                })
                .collect();
            let (_, groups) = groups(&lines, WHOLE, false, |_| true);
            let said: Vec<&str> = groups.iter().map(|g| g.template.as_str()).collect();
            // The statuses of a failed answer are words under any key.
            let plain = "stock short job=\u{1} left=\u{1} wanted=\u{1}";
            let one = groups
                .iter()
                .find(|g| g.template == plain)
                .expect("one sentence");
            assert!(one.count >= 540, "{said:?}");
            assert!(
                said.iter()
                    .all(|s| *s == plain || s.contains("wanted=4") || s.contains("wanted=5")),
                "{said:?}"
            );
        }
    }

    /// What `since` brought that was never there: names, not people or ids, and only a few of them.
    #[test]
    fn a_name_never_seen_before_is_told() {
        let new = |before: &[&str], own: &[&str], since: &[&str]| -> Vec<Vec<String>> {
            let lines = |texts: &[&str], at: i64| -> Vec<Line> {
                let each = texts.iter().enumerate();
                each.map(|(n, t)| line(at + n as i64, *t)).collect()
            };
            let (_, old) = groups(&lines(before, 0), WHOLE, false, |_| false);
            let mut now = lines(own, 0);
            now.extend(lines(since, 1_000));
            let (_, now) = groups(&now, WHOLE, false, |l| l.at >= 1_000);
            assert_eq!((old.len(), now.len()), (1, 1), "{before:?} {since:?}");
            let names = |n: usize| {
                now[0]
                    .new_names(n, &old[0])
                    .into_iter()
                    .map(|v| v.0)
                    .collect()
            };
            (0..now[0].places.len()).map(names).collect()
        };
        let none: Vec<String> = Vec::new();
        for (before, since, told) in [
            (
                "key=FEATURE_X missing",
                "key=STRIPE_KEY missing",
                "STRIPE_KEY",
            ),
            ("host=cache lost", "host=db lost", "db"),
            (
                "missing name=\"feature_x\"",
                "missing name=\"stripe_key\"",
                "stripe_key",
            ),
            (
                r#"{"msg":"lost","host":"cache"}"#,
                r#"{"msg":"lost","host":"db"}"#,
                "db",
            ),
            (
                r#"{"msg":"missing","key":"FEATURE_X"}"#,
                r#"{"msg":"missing","key":"STRIPE_KEY"}"#,
                "STRIPE_KEY",
            ),
            (
                r#"{"msg":"call failed","url":"https://labels.acme.test/orders/57"}"#,
                r#"{"msg":"call failed","url":"https://shop.acme.test/orders/58"}"#,
                "https://shop.acme.test/orders/58",
            ),
            (
                r#"{"msg":"feature read","enabled":true}"#,
                r#"{"msg":"feature read","enabled":false}"#,
                "false",
            ),
        ] {
            assert_eq!(new(&[before], &[], &[since]), [[told]], "{since}");
            // It was there before the deployment, in either window.
            assert_eq!(
                new(&[before, since], &[], &[since]),
                std::slice::from_ref(&none)
            );
            assert_eq!(
                new(&[before], &[since], &[since, before]),
                std::slice::from_ref(&none)
            );
        }
        // Who it was, and which one, change every time.
        for (before, since) in [
            ("user=ana left", "user=leo left"),
            (
                "Order for \"Ana Souza\" packed",
                "Order for \"Leo Lima\" packed",
            ),
            ("host=10.0.0.7 lost", "host=10.0.3.9 lost"),
            (
                r#"{"msg":"call failed","url":"https://labels.acme.test/orders/57"}"#,
                r#"{"msg":"call failed","url":"https://labels.acme.test/orders/58"}"#,
            ),
        ] {
            assert_eq!(
                new(&[before], &[], &[since]),
                std::slice::from_ref(&none),
                "{since}"
            );
        }
        // Many new ones, or names that never come back, are no news.
        let many: Vec<String> = ["a", "b", "c", "d", "e", "f"]
            .map(|n| format!("host={n}x lost"))
            .to_vec();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(
            new(&["host=db lost"], &[], &many),
            std::slice::from_ref(&none)
        );
        assert_eq!(new(&["host=db lost"], &[], &many[1..]).concat().len(), 5);
        assert_eq!(new(&many, &[], &["host=db lost"]), [none]);
    }

    const WHOLE: Window = Window {
        from: 0,
        to: 24_000_000_000_000,
    };

    fn line(at: i64, text: impl Into<String>) -> Line {
        Line {
            at,
            source: "worker".into(),
            worker: Some("courier".into()),
            group: None,
            deployment: None,
            level: Level::Info,
            raised: false,
            text: text.into(),
            trace: None,
        }
    }

    fn corpus() -> Vec<String> {
        include_str!("../../tests/fixtures/logs/corpus.txt")
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with(['#', '=']))
            .map(str::to_owned)
            .collect()
    }

    /// Everything a group says, to compare two readings.
    fn told(groups: Vec<Group>) -> Vec<String> {
        let mut told: Vec<String> = groups
            .into_iter()
            .map(|g| {
                let places: Vec<_> = g
                    .places
                    .iter()
                    .map(|p| {
                        format!(
                            "{:?}{:?}{}{:?}{:?}",
                            p.kind, p.values, p.distinct, p.min, p.max
                        )
                    })
                    .collect();
                format!(
                    "{} {} {} {:?} {places:?}",
                    g.id, g.template, g.count, g.buckets
                )
            })
            .collect();
        told.sort();
        told
    }

    #[test]
    fn the_same_lines_in_any_order_give_the_same_groups_and_ids() {
        let mut lines: Vec<Line> = corpus()
            .into_iter()
            .enumerate()
            .map(|(i, text)| line(i as i64 * 60_000_000_000, text))
            .collect();
        let once = told(groups(&lines, WHOLE, false, |_| true).1);
        let mut rng = StdRng::seed_from_u64(57);
        for _ in 0..5 {
            lines.shuffle(&mut rng);
            in_order(&mut lines);
            assert_eq!(told(groups(&lines, WHOLE, false, |_| true).1), once);
        }
        // An id is what it was the day the contract was written.
        assert_eq!(
            id("worker", Some("courier"), Level::Error, "Ready"),
            "fd2ac304cd44d240"
        );
    }

    #[test]
    fn a_group_counts_dates_and_measures_what_changes() {
        let hour = 3_600_000_000_000;
        let lines = [
            line(0, "Order 57 packed in 1.2s"),
            line(hour, "Order 58 packed in 900 ms"),
            line(hour + 1, "Order 57 packed in 3s"),
            line(24 * hour - 1, "Order 60 packed in 1200 ms"),
            line(24 * hour, "Order 61 packed in 1 ms"),
        ];
        let window = Window {
            from: 0,
            to: 24 * hour,
        };
        let (_, found) = groups(&lines, window, false, |_| true);
        assert_eq!(found.len(), 1);
        let g = &found[0];
        assert_eq!((g.count, g.first, g.last), (4, 0, 24 * hour - 1));
        assert_eq!((g.buckets[0], g.buckets[1], g.buckets[23]), (1, 2, 1));
        assert_eq!(g.buckets.iter().sum::<u64>(), g.count);
        let order = &g.places[0];
        assert_eq!((order.kind, order.distinct), (Kind::Number, 3));
        assert_eq!(order.values[0], ("57".into(), 2));
        assert_eq!((order.min, order.max), (Some(57.0), Some(60.0)));
        let took = &g.places[1];
        assert_eq!(
            (took.kind, took.min, took.max),
            (Kind::Duration, Some(900.0), Some(3000.0))
        );
    }

    #[test]
    fn five_values_at_most_the_commonest_first() {
        let lines: Vec<Line> = (0..60)
            .map(|i| line(i, format!("Order {} packed", i % 9 % 7)))
            .collect();
        let (_, found) = groups(&lines, WHOLE, false, |_| true);
        let place = &found[0].places[0];
        assert_eq!((place.values.len(), place.distinct), (5, 7));
        assert!(
            place
                .values
                .windows(2)
                .all(|w| w[0].1 > w[1].1 || w[0].1 == w[1].1 && w[0].0 < w[1].0)
        );
    }

    #[test]
    fn a_word_a_level_or_a_worker_apart_is_a_group_apart() {
        let mut lines = vec![
            line(0, "Ready"),
            line(1, "Ready"),
            line(2, "Ready"),
            line(3, "Steady"),
        ];
        lines[1].level = Level::Warn;
        lines[2].worker = Some("support".into());
        let ids: std::collections::HashSet<String> = groups(&lines, WHOLE, false, |_| true)
            .1
            .into_iter()
            .map(|g| g.id)
            .collect();
        assert_eq!(ids.len(), 4);
    }

    /// Values put in the same sentence never change it, whatever they are.
    #[test]
    fn values_made_at_random_leave_the_sentence_alone() {
        let mut rng = StdRng::seed_from_u64(57);
        let pick = |rng: &mut StdRng, from: &[u8], n: usize| -> String {
            (0..n)
                .map(|_| char::from(from[rng.gen_range(0..from.len())]))
                .collect()
        };
        let hex = b"0123456789abcdef";
        let crockford = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
        let base62 = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
        let mut missed: HashMap<&str, usize> = HashMap::new();
        for _ in 0..2_000 {
            let uuid = format!(
                "{}-{}-4{}-a{}-{}",
                pick(&mut rng, hex, 8),
                pick(&mut rng, hex, 4),
                pick(&mut rng, hex, 3),
                pick(&mut rng, hex, 3),
                pick(&mut rng, hex, 12)
            );
            let values = [
                ("uuid", uuid),
                ("ulid", format!("01{}", pick(&mut rng, crockford, 24))),
                ("hex", pick(&mut rng, hex, 32)),
                ("sha", pick(&mut rng, hex, 40)),
                ("base62", pick(&mut rng, base62, 22)),
                ("integer", rng.gen_range(0..u64::MAX).to_string()),
                ("decimal", format!("{:.3}", rng.gen_range(-9e6..9e6))),
                ("duration", format!("{}ms", rng.gen_range(0..90_000))),
                (
                    "ip",
                    format!(
                        "10.{}.{}.{}:{}",
                        rng.gen_range(0..=255u8),
                        rng.gen_range(0..=255u8),
                        rng.gen_range(0..=255u8),
                        rng.gen_range(1..=65_535u16)
                    ),
                ),
                (
                    "email",
                    format!(
                        "{}@acme.test",
                        pick(&mut rng, b"abcdefgh.xyz0123456789", 8).trim_matches('.')
                    ),
                ),
            ];
            for (name, value) in values {
                let read = sentence(&format!("Order {value} left the depot"));
                if read.template != format!("Order {MARK} left the depot") {
                    *missed.entry(name).or_default() += 1;
                    if missed[name] < 3 {
                        println!("{name} {value}: {}", read.template.replace(MARK, "{}"));
                    }
                }
            }
        }
        // Twenty-two letters with no digit among them look like a name once in a long while.
        let letters = missed.remove("base62").unwrap_or(0);
        assert!(letters <= 25 && missed.is_empty(), "{letters} {missed:?}");
    }

    /// A number that could be a status is one only where a line speaks of a status.
    #[test]
    fn no_number_of_an_order_is_a_status() {
        for say in [
            "Order {} accepted",
            "Order {} Accepted",
            "Order {} created",
            "Order {} not found",
            "Order {} failed: timeout",
            "Failed to pack order {}",
            "error: order {} has no weight",
            "Packed {} orders",
            "Got {} orders",
            "Returned {} rows",
            "Order {} (error)",
            "Could not reach shelf {} in time",
            "Response has {} items",
            "Retrying order {} after error",
            "GET /orders took {} tries",
            "Order {}, 3 items",
            "order={} done",
            "[{}] ready",
            "({}) ready",
            "Parcel {}: failed",
            "Slow query: {}",
        ] {
            let read: std::collections::HashSet<String> = (0..1_200)
                .map(|n| sentence(&say.replace("{}", &n.to_string())).template)
                .collect();
            assert_eq!(read.len(), 1, "{say}: {read:?}");
        }
    }

    #[test]
    fn strangers_text_never_breaks_it() {
        let mut rng = StdRng::seed_from_u64(57);
        let parts = [
            "'",
            "\"",
            "“",
            "「",
            "」",
            "«",
            "[",
            "]",
            "(",
            ")=(",
            "=",
            ":",
            "::",
            "/",
            "?",
            "&",
            "%",
            "@",
            "-",
            "_",
            ".",
            ",",
            " ",
            "\t",
            "\n",
            "\u{0}",
            "\u{1}",
            "\u{202e}",
            "\u{1b}[31m",
            "\u{1b}",
            "é",
            "日",
            "年",
            "秒",
            "５",
            "²",
            "0",
            "57",
            "1.2",
            "2026-12-23",
            "10:05",
            "Dec",
            "GET",
            "HTTP/1.1",
            "http://",
            "0x",
            "e9",
            "{",
            "}",
            "{0}",
            "\\",
            "Traceback (most recent call last):",
            "    at ",
            "goroutine 1 [running]:",
            "🦀",
            "v1",
            "code",
            "status",
        ];
        for _ in 0..20_000 {
            let text: String = (0..rng.gen_range(1..24))
                .map(|_| parts[rng.gen_range(0..parts.len())])
                .collect();
            let read = sentence(&text);
            assert_eq!(
                read.template.matches(MARK).count(),
                read.holes.len(),
                "{text:?}"
            );
            let lines: Vec<Line> = text
                .lines()
                .enumerate()
                .map(|(i, l)| line(i as i64, l))
                .collect();
            groups(&lines, WHOLE, false, |_| true);
        }
    }

    /// What it takes to fold `text`, the least of three times.
    fn cost(text: &str) -> f64 {
        let lines = [line(0, text)];
        let once = || {
            let started = worked();
            groups(&lines, WHOLE, false, |_| true);
            worked() - started
        };
        (0..3).map(|_| once()).fold(f64::MAX, f64::min)
    }

    /// A line made to be slow costs what any line of its size does: twice as long, about twice as
    /// much. What takes four times as much is a text read again from each of its parts, and minutes
    /// of the log. Sizes are compared, not a clock: this machine may be busy.
    #[test]
    fn a_line_made_to_be_slow_is_not() {
        let _alone = alone();
        let units = [
            "a@",
            "1.",
            "1,",
            "a-",
            "'a",
            "\"a ",
            "a'",
            "::",
            "a:",
            "[",
            "(",
            "=(",
            ")=(",
            "http://",
            "/",
            "%",
            "&a=",
            "-1",
            "“",
            "0x",
            "{\"a\":",
            "1-",
            "A1",
            "a.b@",
            "10:",
            "2026-",
            "e",
            "\\'",
            "error '",
            "«",
            "x=",
            "id=",
            "GET /",
            "9",
            "\u{1b}[",
            // Durations, one after the other.
            "s1,2",
            "1,2s",
            "1s2,3",
            "1m30s1,2",
            "1s 2,3 ",
            // Statuses, and quotes in quotes.
            "404/",
            "404(",
            "error -'a ",
            "error \"'a ",
            "' \"a error ",
            "status=404/",
            "/KB-5os",
            "'#",
            ">\"",
            "x: http://[m",
            "10.0.0.7m",
            "/?}{",
            "/a-5",
            // Traces, and JSON.
            "\n}",
            "\n  a",
            "Caused by: ",
            "\nCaused by: a",
            "\nError: a",
            "x\n    at a (/a.js:1:2)\n",
        ];
        type Text = Box<dyn Fn(usize) -> String>;
        let mut texts: Vec<(String, Text)> = Vec::new();
        for unit in units {
            texts.push((
                format!("{unit:?}"),
                Box::new(move |size| unit.repeat(size / unit.len())),
            ));
            texts.push((
                format!("error {unit:?}"),
                Box::new(move |size| format!("error {} end", unit.repeat(size / unit.len()))),
            ));
        }
        // One path, one host, one version, one run of letters, as long as the line.
        for (head, unit) in [
            ("/", "-5"),
            ("/", "~a"),
            ("/", "ORA-"),
            ("https://", "_A"),
            ("https://", "/1.2"),
            ("http://", "-5"),
            ("", "/2s1A"),
            ("", "/Monse9"),
            ("", "v10.0.0.7"),
            ("", "2s1ORA-10.0.0.7"),
            ("", "Dec 23:e9"),
            ("", "Z“"),
            ("", "日A"),
            ("", "A«"),
        ] {
            texts.push((
                format!("{head:?} {unit:?}"),
                Box::new(move |size| format!("{head}{}", unit.repeat(size / unit.len()))),
            ));
        }
        let mut rng = StdRng::seed_from_u64(57);
        for _ in 0..150 {
            let unit: String = (0..rng.gen_range(2..6))
                .map(|_| units[rng.gen_range(0..units.len())])
                .collect();
            texts.push((
                format!("{unit:?}"),
                Box::new(move |size| unit.repeat(size / unit.len())),
            ));
        }
        for (name, of) in [
            ("keys", r#""k@":@"#),
            ("why", r#""status@":"a @""#),
            ("nested", r#""a@":{"b":[@,{"code":"c@"}]}"#),
        ] {
            texts.push((
                name.into(),
                Box::new(move |size| {
                    let fields: Vec<String> = (0..size / 16)
                        .map(|n| of.replace('@', &n.to_string()))
                        .collect();
                    format!(r#"{{"level":"error",{}}}"#, fields.join(","))
                }),
            ));
        }
        let mut slow = Vec::new();
        for (name, text) in &texts {
            // Read whole: `said.rs` keeps 8 KB of a message, 16 of a JSON line. What is slow is slow
            // each time; a machine that is busy isn't.
            let mut told = String::new();
            let slower = (0..15).all(|_| {
                let (short, long) = (cost(&text(4_000)), cost(&text(16_000)));
                told = format!("{name}: {short:.6} s, four times as long {long:.6} s");
                long > 10.0 * short && long > 0.004
            });
            if slower {
                slow.push(told);
            }
        }
        assert!(slow.is_empty(), "{}", slow.join("\n"));
    }

    /// 20,000 lines in under 300 ms, in a release build (worker.md §4).
    #[test]
    fn twenty_thousand_lines_are_folded_at_once() {
        let corpus = corpus();
        let lines: Vec<Line> = (0..20_000)
            .map(|i| {
                line(
                    i as i64 * 1_000_000,
                    corpus[i % corpus.len()].replace("57", &i.to_string()),
                )
            })
            .collect();
        let _alone = alone();
        let started = worked();
        let (_, found) = groups(&lines, WHOLE, false, |_| true);
        let took = worked() - started;
        println!("20,000 lines, {} groups: {took} s", found.len());
        let limit = if cfg!(debug_assertions) { 30.0 } else { 0.3 };
        assert!(took < limit, "{took} s");
    }
}
