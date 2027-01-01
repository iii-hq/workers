//! Whether an answer is a list of things that look like a private value.
//!
//! Cutting a value out answers a question: who has a worker repeat a list of
//! guesses reads which one is missing. Holding such a list back answers it
//! too, while the same list without the value goes through. So what an answer
//! looks like is told by the answer alone, the same for a list with the value
//! in it and for one without, and it is for the caller to hold both.
//!
//! A value is known here by its kind: how long it is, and what stands at each
//! place, a digit, a letter, a sign. The things of that kind are counted as
//! they are read for cutting, in the same turn over the same text, written as
//! they are, in hexadecimal or in base64.
//!
//! Letters and digits that touch are one run, counted by how many values fit
//! in it side by side. Guesses that overlap get a few more in than that.

use std::collections::HashSet;
use std::hash::{BuildHasher, RandomState};

use super::marks::{ANYWHERE, SHORTEST, digits_of, each_number, is_a_word, whole_base64};

/// So many different things like a key or a password in one answer, and it may
/// be a list of guesses.
pub const MANY_SECRETS: usize = 10;
/// The same for a number that is no key: a phone, a postcode. A page of
/// customers has some of them.
pub const MANY_NUMBERS: usize = 100;
/// Nobody guesses a longer text.
const LONGEST: usize = 128;
/// Letters and digits alone, this long, are what a machine makes: one kind for
/// each length, wherever its signs stand.
const MADE: usize = 40;
/// How many places of a value are compared: a word of the machine.
const PLACES: usize = 64;
/// The signs that stand for one another in a password. Quotes, commas and
/// brackets are what lists are written with.
const SIGNS: &[u8] = b"!#$%&*+-./=?@^_|~";

/// Which characters may stand at one place.
type Set = [u64; 4];

#[derive(Clone, Default)]
pub struct Lists {
    kinds: Vec<Kind>,
    looks: Vec<Look>,
    /// By character and then by look: the places it may stand at.
    places: Vec<u64>,
    /// By look: its last place.
    last: Vec<u64>,
}

#[derive(Clone)]
struct Kind {
    /// `0` a digit, `a` a letter, `m` either in a value that has both, `P` a
    /// sign, `B` a character of base64, and others as they are.
    pattern: Vec<u8>,
    enough: usize,
    /// How many digits it has, however they are separated, with and without
    /// the code of a country.
    digits: Vec<usize>,
}

/// One way to write the values of a kind.
#[derive(Clone)]
struct Look {
    kind: usize,
    len: usize,
    /// The first [`PLACES`] of them.
    sets: Vec<Set>,
    /// Only what has a letter and a digit is one, as the value has. Words are
    /// in every text, and few of them have a digit.
    mixed: bool,
}

/// What was counted in one answer, by kind.
#[derive(Default)]
pub struct Count {
    kinds: Vec<usize>,
    seen: HashSet<u64>,
}

impl Lists {
    /// Count what looks like `value` from now on. `None`: nobody guesses it,
    /// or the answers of any shop have others like it.
    pub fn add(&mut self, value: &str, secret: bool) -> Option<usize> {
        let pattern = pattern(value, secret)?;
        let enough = match secret {
            true => MANY_SECRETS,
            false => MANY_NUMBERS,
        };
        let digits: Vec<usize> = match secret {
            true => Vec::new(),
            false => digits_of(value).iter().map(Vec::len).collect(),
        };
        let known = |kind: &Kind| kind.pattern == pattern && kind.enough == enough;
        if let Some(at) = self.kinds.iter().position(known) {
            return Some(at);
        }
        let kind = self.kinds.len();
        let places: Vec<Vec<u8>> = pattern.iter().map(|sign| standing(*sign)).collect();
        let mixed = pattern.contains(&b'm');
        let mut look = |sets: Vec<Set>, mixed: bool| {
            self.looks.push(Look {
                kind,
                len: sets.len(),
                sets: sets.into_iter().take(PLACES).collect(),
                mixed,
            });
        };
        if digits.is_empty() {
            look(places.iter().map(|bytes| set(bytes)).collect(), mixed);
        }
        look(hexadecimal(&places), false);
        for shift in 0..3 {
            let sets = base64(&places, shift);
            if sets.len() >= ANYWHERE {
                look(sets, false);
            }
        }
        self.kinds.push(Kind {
            pattern,
            enough,
            digits,
        });
        self.index();
        Some(kind)
    }

    fn index(&mut self) {
        let looks = self.looks.len();
        self.places = vec![0; 256 * looks];
        for (at, look) in self.looks.iter().enumerate() {
            for (place, set) in look.sets.iter().enumerate() {
                for byte in 0..256 {
                    if set[byte / 64] >> (byte % 64) & 1 == 1 {
                        self.places[byte * looks + at] |= 1 << place;
                    }
                }
            }
        }
        self.last = self
            .looks
            .iter()
            .map(|look| 1 << (look.sets.len() - 1))
            .collect();
    }

    /// Count in one text, given in each of its readings: `true` for one with
    /// its broken lines joined, which has most of the others in it again.
    pub fn count<'a>(&'a self, count: &mut Count, hasher: &'a RandomState) -> Reader<'a> {
        count.kinds.resize(self.kinds.len(), 0);
        Reader {
            lists: self,
            hasher,
            whole: vec![0; self.kinds.len()],
            joined: vec![0; self.kinds.len()],
        }
    }

    /// Whether so many things of this kind were counted that it is a list.
    pub fn is_list(&self, count: &Count, kind: usize) -> bool {
        count.kinds.get(kind).copied().unwrap_or(0) >= self.kinds[kind].enough
    }

    /// The same, of any kind.
    pub fn is_any_list(&self, count: &Count) -> bool {
        (0..self.kinds.len()).any(|kind| self.is_list(count, kind))
    }
}

/// Counts in one text.
pub struct Reader<'a> {
    lists: &'a Lists,
    hasher: &'a RandomState,
    whole: Vec<usize>,
    joined: Vec<usize>,
}

impl Reader<'_> {
    pub fn read(&mut self, bytes: &[u8], joined: bool, count: &mut Count) {
        let (lists, hasher) = (self.lists, self.hasher);
        let counted = match joined {
            true => &mut self.joined,
            false => &mut self.whole,
        };
        let mut add = |what: (usize, usize), run: &[u8], fit: usize| {
            // The same words tell nothing the second time.
            if count.seen.insert(hasher.hash_one((what, run))) {
                counted[what.0] += fit.max(1);
            }
        };
        lists.runs(bytes, |look, start, end| {
            let Look {
                kind, len, sets, ..
            } = &lists.looks[look];
            let fit = (end - start + len - sets.len()) / len;
            add((*kind, look), &bytes[start..end], fit);
        });
        if lists.kinds.iter().all(|kind| kind.digits.is_empty()) {
            return;
        }
        each_number(bytes, |digits, _| {
            for (at, kind) in lists.kinds.iter().enumerate() {
                let fit = kind.digits.iter().map(|len| digits.len() / len).max();
                if let Some(fit) = fit.filter(|fit| *fit > 0) {
                    add((at, usize::MAX), digits, fit);
                }
            }
        });
    }

    pub fn done(self, count: &mut Count) {
        for ((sum, whole), joined) in count.kinds.iter_mut().zip(self.whole).zip(self.joined) {
            *sum += whole.max(joined);
        }
    }
}

impl Lists {
    /// Each run of things of one look in `bytes`: things that overlap are one.
    fn runs(&self, bytes: &[u8], mut run: impl FnMut(usize, usize, usize)) {
        let looks = self.looks.len();
        let shortest = self.looks.iter().map(|look| look.sets.len()).min();
        if shortest.is_none_or(|shortest| bytes.len() < shortest) {
            return;
        }
        // One bit for each place of a look: what ends here may be its start so
        // far.
        let mut at_place = vec![0u64; looks];
        let mut open = vec![(0usize, 0usize); looks];
        let (mut letter, mut digit) = (0, 0);
        for (at, byte) in bytes.iter().enumerate() {
            let places = &self.places[usize::from(*byte) * looks..][..looks];
            let mut found = 0;
            for ((now, places), last) in at_place.iter_mut().zip(places).zip(&self.last) {
                *now = (*now << 1 | 1) & places;
                found |= *now & last;
            }
            let end = at + 1;
            match byte {
                b'0'..=b'9' => digit = end,
                b'a'..=b'z' | 128.. => letter = end,
                _ => {}
            }
            if found == 0 {
                continue;
            }
            for (at, look) in self.looks.iter().enumerate() {
                if at_place[at] & self.last[at] == 0 {
                    continue;
                }
                let start = end - look.sets.len();
                if look.mixed && letter.min(digit) <= start
                    || look.len < ANYWHERE && !is_a_word(bytes, start, end)
                {
                    continue;
                }
                let (from, to) = open[at];
                if to > start {
                    open[at].1 = end;
                    continue;
                }
                if to > 0 {
                    run(at, from, to);
                }
                open[at] = (start, end);
            }
        }
        for (at, (from, to)) in open.into_iter().enumerate() {
            if to > 0 {
                run(at, from, to);
            }
        }
    }
}

fn pattern(value: &str, secret: bool) -> Option<Vec<u8>> {
    if !(SHORTEST..=LONGEST).contains(&value.len()) {
        return None;
    }
    let letters = value.bytes().any(|b| b.is_ascii_alphabetic() || b > 127);
    // The names, the mail and the streets of other people stand in the
    // answers of any shop: only a number tells a list of guesses there.
    if !secret && letters {
        return None;
    }
    let digits = value.bytes().any(|b| b.is_ascii_digit());
    if value.len() >= MADE && value.bytes().all(|b| standing(b'B').contains(&b)) {
        return Some(vec![b'B'; value.len()]);
    }
    let of = |byte: u8| match byte {
        b'0'..=b'9' if !letters => b'0',
        b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' if digits => b'm',
        b'a'..=b'z' | b'A'..=b'Z' => b'a',
        128.. => 128,
        sign if SIGNS.contains(&sign) => b'P',
        other => other,
    };
    Some(value.bytes().map(of).collect())
}

/// What may stand where a pattern has `sign`.
fn standing(sign: u8) -> Vec<u8> {
    let all = |keep: fn(&u8) -> bool| (0..=255u8).filter(keep).collect();
    match sign {
        b'0' => all(u8::is_ascii_digit),
        b'a' => all(u8::is_ascii_alphabetic),
        b'm' => all(u8::is_ascii_alphanumeric),
        b'B' => all(|b| b.is_ascii_alphanumeric() || b"+/=-_".contains(b)),
        b'P' => SIGNS.to_vec(),
        // A letter with an accent is two, and either may be another's.
        128 => all(|b| b.is_ascii_alphanumeric() || *b > 127),
        other => vec![other],
    }
}

/// `bytes` as they are read, in small letters.
fn set(bytes: &[u8]) -> Set {
    let mut set = [0; 4];
    for byte in bytes {
        let byte = usize::from(byte.to_ascii_lowercase());
        set[byte / 64] |= 1 << (byte % 64);
    }
    set
}

fn hexadecimal(places: &[Vec<u8>]) -> Vec<Set> {
    let digit = |of: fn(u8) -> u8, bytes: &[u8]| {
        let digits: Vec<u8> = bytes
            .iter()
            .map(|b| b"0123456789abcdef"[of(*b) as usize])
            .collect();
        set(&digits)
    };
    places
        .iter()
        .flat_map(|bytes| [digit(|b| b >> 4, bytes), digit(|b| b & 15, bytes)])
        .collect()
}

/// In base64 after `shift` other bytes, as [`whole_base64`] cuts it.
fn base64(places: &[Vec<u8>], shift: usize) -> Vec<Set> {
    const FIRST: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    whole_base64(shift, places.len())
        .map(|at| {
            let bit = at * 6 - shift * 8;
            let (byte, from) = (bit / 8, bit % 8);
            let next: &[u8] = match from {
                0..=2 => &[0],
                _ => &places[byte + 1],
            };
            let mut signs = Vec::new();
            for high in &places[byte] {
                for low in next {
                    let both = u16::from_be_bytes([*high, *low]);
                    let sign = FIRST[usize::from(both >> (10 - from) & 63)];
                    if !signs.contains(&sign) {
                        signs.push(sign);
                    }
                }
            }
            // The other alphabet, for addresses.
            for (one, other) in [(b'+', b'-'), (b'/', b'_')] {
                if signs.contains(&one) {
                    signs.push(other);
                }
            }
            set(&signs)
        })
        .collect()
}
