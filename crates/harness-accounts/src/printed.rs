//! What a CLI printed in its hidden terminal, made readable for the adapter
//! that looks for the page, the code and the outcome in it.

use std::collections::VecDeque;

/// How much of what a CLI printed is kept: its end.
const KEPT: usize = 256 * 1024;
/// A line at least this wide that a link fills to its end may have been cut
/// there by a CLI that wraps its own text (the terminal is far wider).
const WRAPPED_FROM: usize = 60;

/// How a CLI ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exit {
    /// Its status, `None` when a signal ended it.
    pub code: Option<u32>,
}

impl Exit {
    pub fn success(self) -> bool {
        self.code == Some(0)
    }
}

/// The end of what a CLI printed, and where the person's last answer went in.
#[derive(Default)]
pub(crate) struct Screen {
    bytes: VecDeque<u8>,
    start: u64,
    typed_at: u64,
}

impl Screen {
    pub fn push(&mut self, bytes: &[u8]) {
        self.bytes.extend(bytes);
        let over = self.bytes.len().saturating_sub(KEPT);
        self.bytes.drain(..over);
        self.start += over as u64;
    }

    /// A value goes in now: what comes after answers it.
    pub fn typed(&mut self) {
        self.typed_at = self.start + self.bytes.len() as u64;
    }

    /// `quiet`: nothing more came for a while, so its last line is whole.
    pub fn printed(&self, exit: Option<Exit>, quiet: bool) -> Printed {
        let since = self.typed_at.saturating_sub(self.start) as usize;
        let text = |from: usize| {
            let bytes: Vec<u8> = self.bytes.range(from..).copied().collect();
            String::from_utf8_lossy(&bytes).into_owned()
        };
        Printed {
            whole: quiet,
            exit,
            ..Printed::new(text(0), &text(since))
        }
    }
}

/// What an adapter reads ([`Harness::read`](crate::Harness::read)). No
/// `Debug`: it holds the link and the codes.
#[derive(Clone)]
pub struct Printed {
    raw: String,
    text: String,
    answer: String,
    exit: Option<Exit>,
    /// Its last line doesn't go on.
    whole: bool,
}

impl Printed {
    fn new(raw: String, answer: &str) -> Self {
        Self {
            text: plain(&raw),
            answer: plain(answer),
            raw,
            exit: None,
            whole: false,
        }
    }

    /// `raw` as a terminal received it, for an adapter's tests.
    pub fn of(raw: &str) -> Self {
        Self::new(raw.to_string(), raw)
    }

    /// This, then `raw` after the person's answer went in (tests).
    pub fn then(self, raw: &str) -> Self {
        Self::new(self.raw + raw, raw)
    }

    /// This, from a CLI that then ended with `code` (tests).
    pub fn ended(self, code: u32) -> Self {
        Self {
            exit: Some(Exit { code: Some(code) }),
            whole: true,
            ..self
        }
    }

    /// Everything it printed (the last 256 KiB), one line per line, without
    /// colours or any other escape.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// What it printed after the person's last answer went in; everything
    /// while there was none. The terminal may echo the answer here.
    pub fn answer(&self) -> &str {
        &self.answer
    }

    /// Set once it ended: this is all it said.
    pub fn exit(&self) -> Option<Exit> {
        self.exit
    }

    /// The first whole link `wanted` takes: from the terminal's own links
    /// (OSC 8), then from the text. One still arriving is not taken half,
    /// and one the CLI cut at the end of a line is offered joined.
    pub fn link(&self, wanted: impl Fn(&str) -> bool) -> Option<String> {
        osc8(&self.raw)
            .into_iter()
            .map(str::to_string)
            .chain(links(&self.text, self.whole))
            .find(|link| wanted(link))
    }

    /// The first code to type on a page, as services write them: groups of
    /// capitals and digits, `ABCD-EFGH`. Only a whole word.
    pub fn user_code(&self) -> Option<String> {
        let whole = if self.whole {
            self.text.len()
        } else {
            self.text.rfind(char::is_whitespace).unwrap_or(0)
        };
        self.text[..whole]
            .split_whitespace()
            .map(|word| word.trim_matches(|c: char| !c.is_ascii_alphanumeric()))
            .find(|word| is_user_code(word))
            .map(str::to_string)
    }

    /// The last line with text in it.
    pub fn last_line(&self) -> Option<&str> {
        self.text.lines().map(str::trim).rfind(|l| !l.is_empty())
    }
}

/// `ABCD-EFGH` or `ABC-DEF-GHI`: groups of capitals and digits, long enough
/// that `ISO-8859` or `SHA-256` is none.
pub fn is_user_code(word: &str) -> bool {
    let groups: Vec<&str> = word.split('-').collect();
    let shortest = if groups.len() == 2 { 4 } else { 3 };
    (2..=4).contains(&groups.len())
        && groups.iter().all(|group| {
            (shortest..=8).contains(&group.len())
                && group
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        })
}

/// `raw` without escapes: colours go, and a move of the cursor to another
/// place ends the line (a CLI that redraws, Windows' own terminal), so words
/// from two places never touch.
pub fn plain(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => {}
            '\n' => {
                out.push('\n');
                continue;
            }
            // The start of the line again: what follows is drawn over it.
            '\r' => {
                if chars.peek() != Some(&'\n') {
                    out.push('\n');
                }
                continue;
            }
            '\t' => {
                out.push(' ');
                continue;
            }
            c => {
                if !c.is_control() {
                    out.push(c);
                }
                continue;
            }
        }
        match chars.next() {
            // CSI: parameters, then one final byte.
            Some('[') => {
                let last = chars.by_ref().find(|c| ('@'..='~').contains(c));
                match last {
                    Some('A' | 'B' | 'E' | 'F' | 'G' | 'H' | 'd' | 'f') => out.push('\n'),
                    Some('C') => out.push(' '),
                    _ => {}
                }
            }
            // A string (OSC, DCS, SOS, PM, APC): up to BEL or ST.
            Some(']' | 'P' | 'X' | '^' | '_') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' {
                        chars.next_if_eq(&'\\');
                        break;
                    }
                }
            }
            // `ESC ( B` and the like: intermediates, then the final byte.
            Some(' '..='/') => {
                chars.by_ref().find(|c| !(' '..='/').contains(c));
            }
            _ => {}
        }
    }
    out
}

/// The targets of the whole OSC 8 links in `raw`
/// (`ESC ]8;<params>;<uri>`, ended by BEL or `ESC \`).
fn osc8(raw: &str) -> Vec<&str> {
    raw.split("\u{1b}]8;")
        .skip(1)
        .filter_map(|rest| {
            let after = &rest[rest.find(';')? + 1..];
            let uri = &after[..after.find(['\u{7}', '\u{1b}'])?];
            (!uri.is_empty()).then_some(uri)
        })
        .collect()
}

fn in_link(c: char) -> bool {
    c.is_ascii_graphic()
        && !matches!(
            c,
            '"' | '\'' | '`' | '<' | '>' | '\\' | '^' | '{' | '|' | '}'
        )
}

/// The links in `text`, in order; `whole` when nothing more comes. One that
/// looks cut at the end of its line comes joined with the lines after it.
fn links(text: &str, whole: bool) -> Vec<String> {
    let mut found = Vec::new();
    let lines: Vec<&str> = text.split('\n').collect();
    for (at, line) in lines.iter().enumerate() {
        let mut from = 0;
        while let Some(start) = next_link(line, from) {
            let length = line[start..]
                .find(|c| !in_link(c))
                .unwrap_or(line.len() - start);
            let end = start + length;
            from = end;
            let link = &line[start..end];
            // The last line may still be growing.
            let last = at + 1 == lines.len();
            if end == line.trim_end().len() {
                if last && end == line.len() && !whole {
                    continue;
                }
                match rest_of(link, line, &lines[at + 1..], whole) {
                    Rest::None => found.push(tidy(link)),
                    Rest::More(rest) => found.push(tidy(&format!("{link}{rest}"))),
                    Rest::Arriving => {}
                }
            } else {
                found.push(tidy(link));
            }
        }
    }
    found
}

fn next_link(line: &str, from: usize) -> Option<usize> {
    let rest = &line[from..];
    let secure = rest.find("https://");
    let open = rest.find("http://");
    [secure, open]
        .into_iter()
        .flatten()
        .min()
        .map(|at| at + from)
}

enum Rest {
    None,
    More(String),
    /// The line that may be its rest is not all there yet.
    Arriving,
}

/// The rest of a link that ends where `line` does, when a CLI cut it there:
/// the line is wide, and what follows is one bare word on each line, as wide
/// as the first one but for the last.
fn rest_of(link: &str, line: &str, after: &[&str], whole: bool) -> Rest {
    let width = line.trim_end().chars().count();
    if width < WRAPPED_FROM || link.len() < WRAPPED_FROM / 2 {
        return Rest::None;
    }
    let mut rest = String::new();
    for (at, next) in after.iter().enumerate() {
        let word = next.trim();
        let continues = !word.is_empty()
            && word.chars().all(in_link)
            && !word.starts_with("http")
            && !word.ends_with([':', '…'])
            && !word.ends_with("...")
            && !is_user_code(word);
        if !continues {
            break;
        }
        if at + 1 == after.len() && !whole {
            return Rest::Arriving;
        }
        rest.push_str(word);
        if next.trim_end().chars().count() < width {
            break;
        }
    }
    if rest.is_empty() {
        Rest::None
    } else {
        Rest::More(rest)
    }
}

/// `link` without the punctuation of the sentence it stood in.
fn tidy(link: &str) -> String {
    let mut link = link.trim_end_matches(['.', ',', ';', ':', '!', '?', ']']);
    if !link.contains('(') {
        link = link.trim_end_matches(')');
    }
    link.to_string()
}

/// What a person reads of a CLI's own words: one line, at most 300
/// characters, without the `secrets` and without any link's query.
pub(crate) fn told(words: &str, secrets: &[String]) -> String {
    let mut words = plain(words);
    for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
        words = words.replace(secret.as_str(), "…");
    }
    let words: Vec<String> = words
        .split_whitespace()
        .map(|word| match (word.contains("://"), word.split_once('?')) {
            (true, Some((page, _))) => format!("{page}?…"),
            _ => word.to_string(),
        })
        .collect();
    words.join(" ").chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: &str = "https://accounts.example/o/oauth2/auth?client_id=1070917-acme.apps&redirect_uri=urn%3Aietf%3Awg&code_challenge=Zm9vYmFyYmF6cXV4&state=7hQk2mTn9wXy";

    fn any(printed: &Printed) -> Option<String> {
        printed.link(|_| true)
    }

    #[test]
    fn colours_and_strings_go_and_places_stay_apart() {
        assert_eq!(plain("\u{1b}[1;34mOpen\u{1b}[0m this"), "Open this");
        assert_eq!(plain("a\u{1b}]0;title\u{7}b\u{1b}]8;;x\u{1b}\\c"), "abc");
        assert_eq!(plain("one\r\ntwo\rthree"), "one\ntwo\nthree");
        assert_eq!(plain("Code:\u{1b}[5;10HABCD\u{1b}(B-X"), "Code:\nABCD-X");
        assert_eq!(plain("a\u{1b}[3Cb"), "a b");
        // One still arriving is no text.
        assert_eq!(plain("ok\u{1b}[38;5"), "ok");
        assert_eq!(plain("ok\u{1b}]8;;https://half"), "ok");
    }

    #[test]
    fn a_link_is_taken_whole() {
        assert_eq!(any(&Printed::of("Open https://a.example/dev")), None);
        let there = Printed::of("Open \u{1b}[94mhttps://a.example/dev\u{1b}[0m\r\n");
        assert_eq!(any(&there).as_deref(), Some("https://a.example/dev"));
        let ended = Printed::of("https://a.example/dev").ended(0);
        assert_eq!(any(&ended).as_deref(), Some("https://a.example/dev"));
    }

    #[test]
    fn a_sentence_leaves_its_punctuation() {
        for (text, link) in [
            ("Go to https://a.example/dev.\n", "https://a.example/dev"),
            ("(see https://a.example/dev)\n", "https://a.example/dev"),
            ("\"https://a.example/dev\" now\n", "https://a.example/dev"),
            ("https://a.example/x_(y)\n", "https://a.example/x_(y)"),
        ] {
            assert_eq!(any(&Printed::of(text)).as_deref(), Some(link), "{text}");
        }
    }

    #[test]
    fn the_terminals_own_link_wins() {
        let raw = format!("\u{1b}]8;id=1;{LONG}\u{7}Sign in\u{1b}]8;;\u{7}\n");
        assert_eq!(any(&Printed::of(&raw)).as_deref(), Some(LONG));
        assert_eq!(any(&Printed::of("\u{1b}]8;;https://half.example")), None);
    }

    #[test]
    fn a_link_a_cli_wrapped_is_joined() {
        let cut: Vec<&str> = LONG
            .as_bytes()
            .chunks(72)
            .map(|piece| std::str::from_utf8(piece).unwrap())
            .collect();
        let text = format!("Open this link:\n{}\n\nWaiting...\n", cut.join("\n"));
        assert_eq!(any(&Printed::of(&text)).as_deref(), Some(LONG));
        // Not while its last piece may still grow.
        let growing = format!("Open:\n{}", cut.join("\n"));
        assert_eq!(any(&Printed::of(&growing)), None);
    }

    #[test]
    fn what_follows_a_whole_link_is_not_its_rest() {
        for next in ["Waiting...", "ABCD-EFGH", "Code:", "", "Enter the code"] {
            let text = format!("{LONG}\n{next}\nmore\n");
            let found = any(&Printed::of(&text));
            assert_eq!(found.as_deref(), Some(LONG), "{next:?}");
        }
        let short = Printed::of("https://a.example/dev\nABC\n");
        assert_eq!(any(&short).as_deref(), Some("https://a.example/dev"));
    }

    #[test]
    fn a_code_is_a_whole_word_of_groups() {
        let code = |text: &str| Printed::of(text).user_code();
        assert_eq!(
            code("2. Enter it\n   \u{1b}[94mWXYZ-1234\u{1b}[0m\n"),
            Some("WXYZ-1234".into())
        );
        assert_eq!(code("code: WXYZ-12"), None, "still arriving");
        assert_eq!(
            code("2026-12-21 GPT-5 SHA-256 ISO-8859 X-Y ABCDEFGHI-JKLM\n"),
            None
        );
        assert_eq!(code("(ABC-DEF-GHI)\n"), Some("ABC-DEF-GHI".into()));
    }

    #[test]
    fn the_answer_is_what_came_after_the_value() {
        let mut screen = Screen::default();
        screen.push(b"Paste the code: ");
        assert_eq!(screen.printed(None, false).answer(), "Paste the code: ");
        screen.typed();
        screen.push(b"\r\nInvalid code\r\n");
        let printed = screen.printed(None, false);
        assert_eq!(printed.answer(), "\nInvalid code\n");
        assert!(printed.text().starts_with("Paste the code: \nInvalid"));
    }

    #[test]
    fn only_the_end_is_kept() {
        let mut screen = Screen::default();
        screen.push(&vec![b'x'; KEPT]);
        screen.typed();
        screen.push(b"end");
        let printed = screen.printed(None, false);
        assert_eq!(printed.text().len(), KEPT);
        assert_eq!(printed.answer(), "end");
    }

    #[test]
    fn what_is_told_holds_no_secret() {
        let secrets = ["demo-code#state".to_string(), String::new()];
        let words =
            "Error:\u{1b}[31m demo-code#state\u{1b}[0m at https://a.example/cb?code=1\nagain";
        assert_eq!(
            told(words, &secrets),
            "Error: … at https://a.example/cb?… again"
        );
        assert_eq!(told(&"x".repeat(900), &[]).len(), 300);
    }
}
