//! What changed between two readings of a page, and which of it stays.
//!
//! Lines are counted, not aligned: a list in another order is the same page.
//! A change is judged over several close looks. What is there in one and not
//! in the next (an advertisement, a quote of the day, the other variant of a
//! test) is restless, and no news.

use std::collections::{BTreeMap, HashMap, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A line that came and went this often is left out.
const RESTLESS_AFTER: u8 = 2;
/// Until it stayed, or stayed away, for this many looks: short outages must
/// not silence a page for good.
const CALM_LOOKS: u8 = 20;
const MAX_RESTLESS: usize = 500;
const MAX_RESTLESS_CHARS: usize = 500;

const EXCERPT_LINES: usize = 20;
const EXCERPT_LINE_CHARS: usize = 300;

/// The first lines of a change, shortened.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Excerpt {
    /// At most 20 lines of at most 300 characters.
    pub lines: Vec<String>,
    /// How many more lines there were.
    pub more: usize,
}

impl Excerpt {
    pub fn of(lines: &[String]) -> Self {
        Self {
            lines: lines
                .iter()
                .take(EXCERPT_LINES)
                .map(|line| shorten(line, EXCERPT_LINE_CHARS))
                .collect(),
            more: lines.len().saturating_sub(EXCERPT_LINES),
        }
    }
}

pub fn shorten(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Delta {
    /// In every sample, and not in the base.
    pub added: Vec<String>,
    /// In the base, and in no sample.
    pub removed: Vec<String>,
    /// As `removed`, but taken for lines that rotate, so no news.
    pub excused: Vec<String>,
    /// In some samples only.
    pub restless: Vec<String>,
    /// The base with `added` and `removed` applied, in the latest order.
    pub settled: Vec<String>,
}

/// The lines that came and went between close looks.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Restless(BTreeMap<String, Unrest>);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Unrest {
    times: u8,
    here: bool,
    /// Looks since it last came or went.
    calm: u8,
}

impl Restless {
    fn left_out(&self, line: &str) -> bool {
        self.0.get(line).is_some_and(|u| u.times >= RESTLESS_AFTER)
    }

    /// Count `lines`, which just came and went; `latest` is the page now.
    pub fn remember(&mut self, lines: Vec<String>, latest: &[String]) {
        let latest: HashSet<&String> = latest.iter().collect();
        for line in lines {
            let here = latest.contains(&line);
            if let Some(unrest) = self.0.get_mut(&line) {
                unrest.times = unrest.times.saturating_add(1);
            } else if self.0.len() < MAX_RESTLESS && line.chars().count() <= MAX_RESTLESS_CHARS {
                let unrest = Unrest {
                    times: 1,
                    here,
                    calm: 0,
                };
                self.0.insert(line, unrest);
            }
        }
    }

    /// Take in one look: the page, or `None` when it is as at the last one.
    /// Says whether a line calmed down and counts again.
    pub fn look(&mut self, page: Option<&[String]>) -> bool {
        let known = self.0.len();
        let page: Option<HashSet<&String>> = page.map(|lines| lines.iter().collect());
        self.0.retain(|line, unrest| {
            let here = page.as_ref().map_or(unrest.here, |p| p.contains(line));
            unrest.calm = if here == unrest.here {
                unrest.calm + 1
            } else {
                0
            };
            unrest.here = here;
            unrest.calm < CALM_LOOKS
        });
        self.0.len() < known
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

type Counts<'a> = HashMap<&'a str, usize>;

fn count(lines: &[String]) -> Counts<'_> {
    let mut counts = Counts::new();
    for line in lines {
        *counts.entry(line).or_default() += 1;
    }
    counts
}

fn of(counts: &Counts, line: &str) -> usize {
    counts.get(line).copied().unwrap_or(0)
}

/// Compare `base` with the page at one or more close looks, oldest first.
/// In a base that isn't `proven`, seen at one look only, a line may be one that
/// comes and goes.
pub fn compare(
    base: &[String],
    proven: bool,
    samples: &[Vec<String>],
    restless: &Restless,
) -> Delta {
    let Some(latest) = samples.last() else {
        return Delta::default();
    };
    let before = count(base);
    let after: Vec<Counts> = samples.iter().map(|s| count(s)).collect();

    let mut settled = Counts::new();
    // With how many of it every sample has.
    let mut moving = Counts::new();
    let mut anchors: HashSet<&str> = HashSet::new();
    for &line in before.keys().chain(after.iter().flat_map(|c| c.keys())) {
        let was = of(&before, line);
        let low = after.iter().map(|c| of(c, line)).min().unwrap_or(0);
        let high = after.iter().map(|c| of(c, line)).max().unwrap_or(0);
        if restless.left_out(line) {
            // Kept as it was, for when it has calmed down.
            settled.insert(line, was);
            moving.insert(line, low);
            continue;
        }
        // More than it was in every sample, or less in every one, stays.
        settled.insert(line, was.clamp(low, high));
        if low != high {
            moving.insert(line, low);
        } else if was == 1 && low == 1 {
            anchors.insert(line);
        }
    }

    // How many restless lines each sample has behind which steady one: in a
    // base of one look, as many lines that went from there made room for them,
    // as one quote did for the next. Only as many as every sample has: a line
    // in one of them replaced nothing. This guess is for what went before the
    // first of the close looks. What one of them saw is in `settled`, and
    // proven when it goes, unless they had to begin again. Without the guess,
    // each page with a quote that changes at every look would be news.
    let restless_at: Vec<_> = samples
        .iter()
        .map(|sample| {
            let mut so_far = Counts::new();
            let mut here: HashMap<Option<&str>, usize> = HashMap::new();
            for (line, place) in placed(sample, &anchors) {
                let nth = so_far.entry(line).or_default();
                *nth += 1;
                if moving.get(line).is_some_and(|low| *nth > *low) {
                    *here.entry(place).or_default() += 1;
                }
            }
            here
        })
        .collect();
    let room = |place: &Option<&str>| {
        let here = restless_at.iter().map(|at| at.get(place).copied());
        here.min().flatten().unwrap_or(0)
    };

    let mut left = before.clone();
    let mut added = Vec::new();
    for line in latest {
        let (was, now) = (of(&left, line), of(&settled, line));
        if now > was {
            added.push(line.clone());
            left.insert(line, was + 1);
        }
    }
    let mut left = before;
    let mut gone = Vec::new();
    let mut gone_from: HashMap<Option<&str>, usize> = HashMap::new();
    for (line, place) in placed(base, &anchors) {
        let (was, now) = (of(&left, line), of(&settled, line));
        if was > now {
            left.insert(line, was - 1);
            gone.push((line, place));
            *gone_from.entry(place).or_default() += 1;
        }
    }
    let (mut removed, mut excused) = (Vec::new(), Vec::new());
    for (line, place) in gone {
        if proven || gone_from[&place] > room(&place) {
            removed.push(line.to_string());
        } else {
            excused.push(line.to_string());
        }
    }

    let mut budget = settled;
    let settled = latest
        .iter()
        .chain(base)
        .filter(|line| match budget.get_mut(line.as_str()) {
            Some(n) if *n > 0 => {
                *n -= 1;
                true
            }
            _ => false,
        })
        .cloned()
        .collect();
    Delta {
        added,
        removed,
        excused,
        restless: moving
            .into_keys()
            .filter(|line| !restless.left_out(line))
            .map(str::to_string)
            .collect(),
        settled,
    }
}

/// Each line with the nearest anchor above it.
fn placed<'a>(lines: &'a [String], anchors: &HashSet<&'a str>) -> Vec<(&'a str, Option<&'a str>)> {
    let mut place = None;
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        out.push((line.as_str(), place));
        if anchors.contains(line.as_str()) {
            place = Some(line.as_str());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.split('|').map(str::to_string).collect()
    }

    fn delta(base: &str, samples: &[&str]) -> Delta {
        let samples: Vec<_> = samples.iter().map(|s| lines(s)).collect();
        compare(&lines(base), false, &samples, &Restless::default())
    }

    #[test]
    fn says_what_came_and_what_went() {
        let d = delta("Shop|Price 10|Sold out", &["Shop|Price 12|Sold out"]);
        assert_eq!(d.added, ["Price 12"]);
        assert_eq!(d.removed, ["Price 10"]);
        assert_eq!(d.settled, lines("Shop|Price 12|Sold out"));
    }

    #[test]
    fn another_order_is_the_same_page() {
        let d = delta("a|b|c", &["c|a|b"]);
        assert!(d.added.is_empty() && d.removed.is_empty(), "{d:?}");
    }

    #[test]
    fn counts_equal_lines() {
        let d = delta("free|free|taken", &["free|taken|taken"]);
        assert_eq!((d.added, d.removed), (lines("taken"), lines("free")));
    }

    #[test]
    fn only_what_every_look_saw_is_a_change() {
        let d = delta(
            "Shop|Price 10",
            &["Shop|Price 12|Ad 1", "Shop|Price 12|Ad 2"],
        );
        assert_eq!(d.added, ["Price 12"]);
        assert_eq!(d.settled, lines("Shop|Price 12"), "no advertisement kept");
    }

    #[test]
    fn a_rotating_line_is_no_news_and_hides_no_removal_elsewhere() {
        let d = delta(
            "Quote|q0|Stock|yes",
            &["Quote|q1|Stock|yes", "Quote|q2|Stock|yes"],
        );
        assert!(d.added.is_empty() && d.removed.is_empty(), "{d:?}");
        let d = delta("Quote|q0|Stock|yes", &["Quote|q1|Stock", "Quote|q2|Stock"]);
        assert_eq!(d.removed, ["yes"]);
        let d = delta("Quote|q0|yes", &["Quote|q1", "Quote|q2"]);
        assert_eq!(d.removed, ["q0", "yes"], "more went than the quote");
        let d = delta(
            "Quote|q0|Stock|no",
            &["Quote|q1|Stock|yes", "Quote|q2|Stock|yes"],
        );
        assert_eq!((d.removed, d.excused), (lines("no"), lines("q0")));
        let looks = [lines("Quote|q1"), lines("Quote|q2")];
        let d = compare(&lines("Quote|yes"), true, &looks, &Restless::default());
        assert_eq!(d.removed, ["yes"], "beside a quote that is known to rotate");
    }

    #[test]
    fn a_line_that_one_look_had_too_many_hides_nothing_that_went() {
        for looks in [
            ["Shop|Foot", "Shop|Ad|Foot", "Shop|Foot"],
            ["Shop|Ad|Foot", "Shop|Foot", "Shop|Foot"],
            ["Shop|Ad 1|Foot", "Shop|Foot", "Shop|Ad 2|Foot"],
        ] {
            assert_eq!(delta("Shop|Sold out|Foot", &looks).removed, ["Sold out"]);
        }
        let looks = ["Shop|free|free", "Shop|free|free|free", "Shop|free|free"];
        let d = delta("Shop|free|free|Sold out", &looks);
        assert_eq!(d.removed, ["Sold out"], "only the third one is restless");
    }

    #[test]
    fn a_line_that_came_and_went_twice_is_left_out() {
        let mut restless = Restless::default();
        restless.remember(lines("B"), &lines("A|x"));
        let (base, seen) = (lines("A|x"), [lines("A|x|B")]);
        assert_eq!(compare(&base, true, &seen, &restless).added, ["B"]);
        restless.remember(lines("B"), &lines("A|x"));
        assert!(compare(&base, true, &seen, &restless).added.is_empty());
        let calmed = (0..=CALM_LOOKS).filter(|_| restless.look(Some(&seen[0])));
        assert_eq!(calmed.count(), 1);
        assert_eq!(
            compare(&base, true, &seen, &restless).added,
            ["B"],
            "it stayed"
        );
    }

    #[test]
    fn an_excerpt_is_short() {
        let many: Vec<_> = (0..30).map(|n| format!("{n}{}", "ä".repeat(400))).collect();
        let e = Excerpt::of(&many);
        assert_eq!((e.lines.len(), e.more), (20, 10));
        assert_eq!(e.lines[0].chars().count(), 301);
    }
}
