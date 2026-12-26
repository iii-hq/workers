//! The line a person reads before they allow a call: what it does and where,
//! whole or not at all, and what somebody wrote as far as it fits. Nothing in
//! it passes for something else: words that are not the worker's own stand in
//! quotes, and what nobody sees is written by its number.

/// As much as an approval gate shows of a line.
pub const LINE: usize = 256;
/// The least of a text that has to fit: nobody says yes to words of which they
/// see none.
const LEAST: usize = 12;
/// The room for the words about a text's length, and some more. A text that is cut
/// can be longer by so much than the whole one.
const LENGTH: usize = 60;
/// A text gives up this much before a name gives way to a count.
const READABLE: usize = 60;
/// As many names as are tried; the others are counted.
const NAMES: usize = 12;

/// A piece of a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// The worker's own words, and what may never be cut ([`whole`]).
    Own(String),
    /// Words the person knows by their start, in at most so many characters.
    Start(String, usize),
    /// A text whose length matters: a cut one says how long it is.
    Text(String),
    /// Who is told, after `, telling `: `always` whole or not at all, of `names` as
    /// many as fit, and how many others there are, `more` among them.
    Telling {
        always: Vec<String>,
        names: Vec<String>,
        more: usize,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line(Vec<Part>);

impl Line {
    pub fn own(mut self, words: impl Into<String>) -> Self {
        self.0.push(Part::Own(words.into()));
        self
    }

    pub fn start(mut self, words: impl Into<String>, most: usize) -> Self {
        self.0.push(Part::Start(words.into(), most));
        self
    }

    pub fn text(mut self, words: impl Into<String>) -> Self {
        self.0.push(Part::Text(words.into()));
        self
    }

    pub fn telling(mut self, always: Vec<String>, names: Vec<String>, more: usize) -> Self {
        self.0.push(Part::Telling {
            always,
            names,
            more,
        });
        self
    }

    pub fn and(mut self, more: Line) -> Self {
        self.0.extend(more.0);
        self
    }

    /// The line with the most in it that fits. None when what may not be cut has
    /// no room.
    pub fn fit(&self) -> Option<String> {
        let names = self.0.iter().map(|part| match part {
            Part::Telling { names, .. } => names.len().min(NAMES),
            _ => 0,
        });
        let names = names.max().unwrap_or(0);
        for least in [READABLE, LEAST] {
            for names in (0..=names).rev() {
                // A short text may have room whole and none when it is cut.
                let first = (least..=least + LENGTH)
                    .find_map(|most| Some((most, self.written(most, names)?)));
                let Some((most, line)) = first else {
                    continue;
                };
                // A text can't grow by more than what is left, and the words about
                // its length, which go once it is whole.
                let left = LINE - line.chars().count();
                let mut longest = (most..=LINE.min(most + left + LENGTH)).rev();
                return longest.find_map(|most| self.written(most, names));
            }
        }
        None
    }

    /// How many characters it is too long at its shortest.
    pub fn over(&self) -> usize {
        let long = |most| -> usize { self.pieces(most, 0).map(|next| next.chars().count()).sum() };
        let least = (LEAST..=LEAST + LENGTH).map(long).min().unwrap_or(0);
        least.saturating_sub(LINE)
    }

    fn written(&self, most: usize, names: usize) -> Option<String> {
        let mut line = String::new();
        let mut long = 0;
        for next in self.pieces(most, names) {
            long += next.chars().count();
            if long > LINE {
                return None;
            }
            line.push_str(&next);
        }
        Some(line)
    }

    fn pieces(&self, most: usize, shown: usize) -> impl Iterator<Item = String> {
        self.0.iter().map(move |part| match part {
            Part::Own(words) => words.clone(),
            Part::Start(words, cap) => started(words, most.min(*cap)).0,
            Part::Text(words) => sized(words, most),
            Part::Telling {
                always,
                names,
                more,
            } => telling(always, names, shown, *more),
        })
    }
}

fn telling(always: &[String], names: &[String], shown: usize, more: usize) -> String {
    let shown = &names[..shown.min(names.len())];
    let more = more + names.len() - shown.len();
    let said: Vec<&str> = always.iter().chain(shown).map(String::as_str).collect();
    match (said.len(), more) {
        (0, 0) => String::new(),
        (0, 1) => ", telling 1 person or group".into(),
        (0, more) => format!(", telling {more} people or groups"),
        (_, 0) => format!(", telling {}", said.join(", ")),
        (_, more) => format!(", telling {} and {more} more", said.join(", ")),
    }
}

/// In quotes and whole. One that is longer than a line has no room anywhere, so
/// it is not read to its end.
pub fn whole(words: &str) -> String {
    let mut out = String::from("\"");
    let mut before = None;
    let mut rest = words.chars().take(LINE + 1).peekable();
    while let Some(c) = rest.next() {
        out.push_str(&shown(before, c, rest.peek().copied()));
        before = Some(c);
    }
    out.push('"');
    out
}

/// In quotes, in at most `most` characters, and whether something is missing. It
/// is cut between letters, and never inside the host of a link: the start of a
/// host can read as another one.
pub fn started(words: &str, most: usize) -> (String, bool) {
    let mut pieces: Vec<(usize, String)> = Vec::new();
    let mut long = 2;
    let mut before = None;
    let mut end = None;
    let mut rest = words.char_indices().peekable();
    while let Some((at, c)) = rest.next() {
        let piece = shown(before, c, rest.peek().map(|(_, next)| *next));
        long += piece.chars().count();
        if long > most {
            end = Some(at);
            break;
        }
        pieces.push((at, piece));
        before = Some(c);
    }
    let Some(mut end) = end else {
        let all: String = pieces.into_iter().map(|(_, piece)| piece).collect();
        return (format!("\"{all}\""), false);
    };
    // Room for the mark, and nothing that belongs to the letter before the cut.
    let length = |pieces: &[(usize, String)]| -> usize {
        pieces.iter().map(|(_, piece)| piece.chars().count()).sum()
    };
    while length(&pieces) + 3 > most || words[end..].starts_with(joins) {
        match pieces.pop() {
            Some((at, _)) => end = at,
            None => break,
        }
    }
    if let Some(link) = split_link(words, end) {
        pieces.retain(|(at, _)| *at < link);
    }
    let start: String = pieces.into_iter().map(|(_, piece)| piece).collect();
    (format!("\"{start}…\""), true)
}

/// Where the link begins that a cut at `end` would split before the end of its
/// host.
fn split_link(words: &str, end: usize) -> Option<usize> {
    let ends = |c: char| c.is_whitespace() || "/?#|>".contains(c);
    let signs = words.match_indices("://").map(|(sign, _)| sign);
    // The name before the sign is short: `https`.
    let mut near = signs.take_while(|sign| *sign < end + 16);
    near.find_map(|sign| {
        let host = &words[sign + 3..];
        let host_ends = sign + 3 + host.find(ends).unwrap_or(host.len());
        let before = words[..sign].trim_end_matches(|c: char| c.is_ascii_alphanumeric());
        (before.len() < end && end < host_ends).then_some(before.len())
    })
}

/// A text, and how long it is when it is cut.
fn sized(words: &str, most: usize) -> String {
    match started(words, most) {
        (shown, false) => shown,
        (shown, true) => format!(
            "{shown} ({} characters: open the whole call)",
            grouped(words.chars().count())
        ),
    }
}

/// `3200` as `3,200`.
pub fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// A letter as the line has it: what could end the quotes is escaped, and what
/// nobody sees, turns the direction or ends the line stands by its number. The
/// two that emoji are made of stand where they make one.
fn shown(before: Option<char>, c: char, after: Option<char>) -> String {
    let makes_one = match c {
        '\u{fe0f}' => before.is_some_and(is_picture),
        '\u{200d}' => {
            before.is_some_and(|c| is_picture(c) || c == '\u{fe0f}')
                && after.is_some_and(is_picture)
        }
        _ => false,
    };
    if makes_one {
        return c.to_string();
    }
    match c {
        '\'' => return c.to_string(),
        c if is_blank(c) => return c.escape_unicode().to_string(),
        _ => {}
    }
    // After another letter, so that an accent of its own stays one.
    let text = format!("a{c}");
    text.escape_debug().skip(1).collect()
}

/// Letters that show nothing and that Rust prints all the same.
fn is_blank(c: char) -> bool {
    matches!(c,
        '\u{34f}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
        | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{ffa0}' | '\u{e0000}'..='\u{e0fff}')
}

fn is_picture(c: char) -> bool {
    matches!(c, '\u{2190}'..='\u{2bff}' | '\u{1f000}'..='\u{1faff}') && c != '\u{2800}'
}

/// Whether a letter belongs to the one before it: an accent, or a part of an emoji.
fn joins(c: char) -> bool {
    matches!(c, '\u{200d}' | '\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}')
        // By itself an accent is escaped, and after a letter it isn't.
        || (!c.is_ascii() && shown(None, c, None).chars().count() == 1 && c.escape_debug().count() > 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_nobody_sees_stands_by_its_number_and_quotes_do_not_end() {
        for (given, line) in [
            ("See you", r#""See you""#),
            ("it's \"done\"\\", r#""it's \"done\"\\""#),
            ("a\nSlack: b\tc", r#""a\nSlack: b\tc""#),
            ("pay\u{202e}001", r#""pay\u{202e}001""#),
            (
                "a\u{200b}b\u{ad}c\u{3164}\u{2800}",
                r#""a\u{200b}b\u{ad}c\u{3164}\u{2800}""#,
            ),
            ("a\u{fe0f}b\u{200d}c", r#""a\u{fe0f}b\u{200d}c""#),
            // Other writing, accents and emoji stay what they are.
            ("Zoë e\u{301}té สวัสดี नमस्ते", "\"Zoë e\u{301}té สวัสดี नमस्ते\""),
            ("❤\u{fe0f} 👩\u{200d}🚀 👍🏽", "\"❤\u{fe0f} 👩\u{200d}🚀 👍🏽\""),
        ] {
            assert_eq!(whole(given), line);
            assert_eq!(started(given, LINE), (line.to_string(), false));
        }
    }

    #[test]
    fn a_cut_text_shows_it_and_says_how_long_it_is() {
        assert_eq!(started("abcdefgh", 10), ("\"abcdefgh\"".into(), false));
        assert_eq!(started("abcdefghi", 10), ("\"abcdefg…\"".into(), true));
        assert_eq!(
            sized(&"é".repeat(1204), 10),
            "\"ééééééé…\" (1,204 characters: open the whole call)"
        );
        // Never between a letter and what belongs to it.
        assert_eq!(started("abcdefe\u{301}xyz", 10).0, "\"abcdef…\"");
        assert_eq!(started("abcde👩\u{200d}🚀xyz", 9).0, "\"abcde…\"");
        // An escape is whole too.
        assert_eq!(started("abcd\u{202e}xyz", 10).0, "\"abcd…\"");
    }

    #[test]
    fn a_host_is_shown_whole_or_not_at_all() {
        let text = "See https://example.com.evil.test/login now";
        for most in 5..40 {
            let (line, _) = started(text, most);
            assert!(
                !line.contains("http") || line.contains("https://example.com.evil.test"),
                "{line}"
            );
        }
        assert!(started(text, 40).0.contains("evil.test/"));
    }

    #[test]
    fn what_may_not_be_cut_is_whole_and_the_text_takes_the_rest() {
        let line = |how: usize, text: &str, names: usize| {
            Line::default()
                .own("h".repeat(how))
                .telling(vec!["@here".into()], vec!["\"Ann\"".into(); names], 0)
                .own(": ")
                .text(text)
                .fit()
        };
        assert_eq!(line(3, "Hi", 0).unwrap(), "hhh, telling @here: \"Hi\"");
        assert_eq!(
            line(3, "Hi", 1).unwrap(),
            "hhh, telling @here, \"Ann\": \"Hi\""
        );
        let long = "t".repeat(5000);
        for how in 0..=LINE {
            for names in [0, 1, 3, 40] {
                let Some(line) = line(how, &long, names) else {
                    assert!(how > 170, "{how} {names}");
                    continue;
                };
                assert!(line.chars().count() <= LINE, "{line}");
                assert!(line.starts_with(&"h".repeat(how)), "{line}");
                assert!(line.contains(&"t".repeat(LEAST - 3)), "{line}");
                assert!(
                    line.ends_with("(5,000 characters: open the whole call)"),
                    "{line}"
                );
                assert!(line.contains(", telling @here"), "{line}");
            }
        }
        assert_eq!(line(LINE, "x", 0), None);
    }

    /// Cut, a short text is longer than whole, by the words about its length. So the
    /// words beside it give way first.
    #[test]
    fn a_short_text_that_has_room_whole_is_whole() {
        let line = |room: usize| {
            Line::default()
                .own("h".repeat(LINE - room))
                .start("Shall we meet? ".repeat(9), 60)
                .text("Invoice 13!")
        };
        // 13 for the text in its quotes, and as many for the start of the other.
        for room in 26..=80 {
            let line = line(room).fit().expect("it has room");
            assert!(line.ends_with(r#"…""Invoice 13!""#), "{room}: {line}");
        }
        assert_eq!((line(25).fit(), line(25).over()), (None, 1));
        // One that is longer than what is always shown of a text.
        let long = "t".repeat(90);
        let line = Line::default().own("h".repeat(LINE - 92)).text(&*long);
        assert!(line.fit().unwrap().ends_with(&format!("h\"{long}\"")));
    }

    #[test]
    fn names_that_do_not_fit_are_counted() {
        let names: Vec<String> = (0..40).map(|n| format!("\"Person {n:02}\"")).collect();
        let line = Line::default().own("x").telling(vec![], names, 3);
        let line = line.own(": ").text("Hi");
        let line = line.fit().unwrap();
        assert!(line.contains("\"Person 11\" and 31 more: \"Hi\""), "{line}");
    }

    #[test]
    fn nobody_is_told_without_a_word_and_a_line_says_how_much_too_long_it_is() {
        let only = |names: usize, more: usize| {
            let names = vec!["n".repeat(300); names];
            let line = Line::default().own("x").telling(vec![], names, more);
            line.fit().unwrap()
        };
        assert_eq!(only(0, 0), "x");
        assert_eq!(only(1, 0), "x, telling 1 person or group");
        assert_eq!(only(1, 2), "x, telling 3 people or groups");
        let long = |how: usize| Line::default().own("h".repeat(how)).own("!");
        assert_eq!((long(LINE - 1).over(), long(LINE + 4).over()), (0, 5));
    }
}
