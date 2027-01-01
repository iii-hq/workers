//! What a text leaves to the shell that runs it: in `$T compose down` that
//! shell puts the name in, and it may be iii's.

use std::ops::Range;

use super::{CALLS, SUBCOMMANDS, subcommands};

/// How many words after a name are looked at for a subcommand.
const FAR: usize = 16;
/// How long `[…]` after a variable may be.
const INDEX: usize = 32;
const QUOTES: [char; 2] = ['\'', '"'];
/// What ends a command, in most languages.
const ENDS: [char; 14] = [
    '\n', '\r', ';', '|', '&', '(', ')', '<', '>', ',', ']', '}', '+', '`',
];

/// Something in a text that a shell puts another in the place of.
struct Opened {
    /// What is in its brackets.
    inside: Range<usize>,
    after: usize,
    /// It is `` `name` ``, as a text about code writes a name.
    prose: bool,
}

struct Word {
    end: usize,
    /// A shell opens some of it, and it can be iii's name then: what is written
    /// out of its last part is of that name.
    fits: bool,
    /// The quotes around what is opened are around that alone.
    alone: bool,
}

struct Text<'a> {
    text: &'a str,
    /// Where each bracket is closed.
    closed: Vec<usize>,
}

/// Whether `text`, its quotes in it and its backslashes gone, has a name that
/// a shell opens and that a subcommand of iii, written out, comes after. After
/// one that is opened too it says nothing: `print $1, $2`.
pub fn may_name_iii(text: &str) -> bool {
    if !text.contains(['$', '`']) {
        return false;
    }
    let text = Text {
        text,
        closed: closed(text.as_bytes()),
    };
    let whole = 0..text.text.len();
    let mut left = vec![whole];
    while let Some(range) = left.pop() {
        let mut at = range.start;
        while at < range.end {
            let word = text.word(at, range.end, &mut left);
            if word.fits && text.may_be_iii(at, &word) {
                return true;
            }
            at = word.end.max(at + 1);
        }
    }
    false
}

/// Where each `(` and `{` is closed; the end of the text for one that is not.
fn closed(text: &[u8]) -> Vec<usize> {
    let mut closed = vec![text.len(); text.len()];
    let mut open = [Vec::new(), Vec::new()];
    for (at, byte) in text.iter().enumerate() {
        match byte {
            b'(' => open[0].push(at),
            b'{' => open[1].push(at),
            b')' | b'}' => {
                if let Some(from) = open[usize::from(*byte == b'}')].pop() {
                    closed[from] = at;
                }
            }
            _ => {}
        }
    }
    closed
}

fn is_quote(byte: u8) -> bool {
    matches!(byte, b'\'' | b'"')
}

impl Text<'_> {
    fn bytes(&self) -> &[u8] {
        self.text.as_bytes()
    }

    /// What a shell opens at `at`. A number, as `$?` and `$#` are, is no name.
    fn opened(&self, at: usize, end: usize) -> Option<Opened> {
        let bytes = &self.bytes()[..end];
        if bytes[at] == b'`' {
            let inside = at + 1..at + 1 + self.text[at + 1..end].find('`')?;
            return Some(Opened {
                after: inside.end + 1,
                prose: !self.text[inside.clone()].contains([' ', '\t', '\n']),
                inside,
            });
        }
        let name = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
        if bytes[at] != b'$' {
            return None;
        }
        // `$=T` is one of zsh's.
        let flag = bytes.get(at + 1).is_some_and(|byte| b"=~^".contains(byte));
        let from = at + 1 + usize::from(flag);
        let (inside, after) = match bytes.get(from)? {
            b'(' | b'{' => {
                let to = self.closed[from].min(end);
                (from + 1..to, end.min(to + 1))
            }
            b'@' | b'*' => (from..from, from + 1),
            byte if name(*byte) => {
                let to = from + bytes[from..].iter().take_while(|it| name(**it)).count();
                let index = bytes[to..].iter().take(INDEX).position(|it| *it == b']');
                let index = index.filter(|_| bytes.get(to) == Some(&b'['));
                (from..from, index.map_or(to, |index| to + index + 1))
            }
            _ => return None,
        };
        Some(Opened {
            inside,
            after,
            prose: false,
        })
    }

    /// The word that begins at `at`. What is in the brackets of what a shell
    /// opens goes to `left`.
    fn word(&self, at: usize, end: usize, left: &mut Vec<Range<usize>>) -> Word {
        let bytes = self.bytes();
        let is_word = |byte: u8| byte.is_ascii_alphanumeric() || b"_-./:=@~%".contains(&byte);
        let mut to = at;
        let (mut opened, mut other) = (false, false);
        // The quotes right before what a shell opens, and those since.
        let (mut before, mut since) = (0, 0);
        while to < end {
            let byte = bytes[to];
            if let Some(it) = self.opened(to, end) {
                opened = true;
                other |= it.prose;
                since = 0;
                to = it.after;
                left.push(it.inside);
                continue;
            }
            match byte {
                _ if is_quote(byte) => {
                    // What is before a quote is of another word in most
                    // languages: `f"$T ps"`.
                    if !opened {
                        other = false;
                        before += 1;
                    }
                    since += 1;
                }
                // Another part: of a path, or a value.
                b'/' | b'=' => {
                    (opened, other) = (false, false);
                    (before, since) = (0, 0);
                }
                // A make's own, before a command: `@$(T) ps`.
                b'@' | b'-' if to == at => {}
                b'i' | b'I' => {}
                _ if is_word(byte) || !byte.is_ascii() => other = true,
                _ => break,
            }
            if !opened && !is_quote(byte) {
                before = 0;
            }
            to += 1;
        }
        Word {
            end: to,
            fits: opened && !other,
            alone: before == since,
        }
    }

    /// Whether `word`, from `start` on, is where a command is named, with a
    /// subcommand of iii after it.
    fn may_be_iii(&self, start: usize, word: &Word) -> bool {
        !(word.alone && self.is_an_options(start)) && self.a_subcommand_follows(word.end)
    }

    /// Whether the word is what an option is given: `make -C $DIR build`.
    fn is_an_options(&self, start: usize) -> bool {
        let is_option = |word: &str| word.starts_with('-') && !["-", "--"].contains(&word);
        let line = &self.text[..start];
        let before = line.trim_end_matches([' ', '\t']);
        let given = || {
            before
                .rsplit(char::is_whitespace)
                .next()
                .is_some_and(is_option)
        };
        let own = self.text[start..].strip_prefix('-');
        own.is_some_and(|own| !own.starts_with('$')) || before.len() < line.len() && given()
    }

    fn a_subcommand_follows(&self, end: usize) -> bool {
        let (before, line) = self.text.split_at(end);
        let after = line.trim_start_matches([' ', '\t']);
        // One of awk's own, and a text put after it: `print $1 " ps"`.
        let text = after.strip_prefix(QUOTES);
        let text = text.is_some_and(|text| text.starts_with([' ', '\t']));
        if after.len() == line.len() || text && !before.ends_with(QUOTES) {
            return false;
        }
        let mut ended = false;
        let words = after.split([' ', '\t']).take(FAR).map_while(|word| {
            if ended {
                return None;
            }
            let said = word.split(ENDS).next().unwrap_or_default();
            ended = said.len() < word.len();
            Some(said.trim_matches(QUOTES))
        });
        let known = |word: &str| CALLS.contains(&word) || SUBCOMMANDS.contains(&word);
        subcommands(words.filter(|word| !word.is_empty())).any(known)
    }
}
