//! What a CLI printed in its hidden terminal, made readable for the adapter
//! that looks for the page, the code and the outcome in it.

use std::collections::VecDeque;

/// How much of what a CLI printed is kept: its beginning, where the page is,
/// and its end, where the outcome is.
const KEPT: usize = 256 * 1024;
/// How much of that is the beginning, at most.
const HEAD: usize = 64 * 1024;
/// A line at least this wide that a link fills to its end may have been cut
/// there by a CLI that wraps its own text (the terminal is far wider).
const WRAPPED_FROM: usize = 60;
/// More than any sign-in link has.
const LINK_MAX: usize = 16 * 1024;
/// The widths CLIs wrap at when they don't ask the terminal.
const WRAP_WIDTHS: [usize; 10] = [64, 70, 72, 74, 76, 78, 79, 80, 100, 120];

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

/// What a CLI printed, and where the person's last answer went in.
#[derive(Default)]
pub(crate) struct Screen {
    bytes: VecDeque<u8>,
    /// Where the beginning that is kept ends, once something was left out.
    head: Option<usize>,
    typed: usize,
}

impl Screen {
    pub fn push(&mut self, bytes: &[u8]) {
        self.bytes.extend(bytes);
        let over = self.bytes.len().saturating_sub(KEPT);
        if over == 0 {
            return;
        }
        let head = *self.head.get_or_insert_with(|| {
            let line = self.bytes.range(..HEAD).rposition(|byte| *byte == b'\n');
            line.map_or(0, |end| end + 1)
        });
        self.bytes.drain(head..head + over);
        if self.typed > head {
            self.typed = self.typed.saturating_sub(over).max(head);
        }
    }

    /// A value goes in now: what comes after answers it.
    pub fn typed(&mut self) {
        self.typed = self.bytes.len();
    }

    /// `quiet`: nothing more came for a while, so its last line is whole.
    pub fn printed(&self, exit: Option<Exit>, quiet: bool) -> Printed {
        let text = |from: usize| {
            let bytes: Vec<u8> = self.bytes.range(from..).copied().collect();
            String::from_utf8_lossy(&bytes).into_owned()
        };
        Printed {
            whole: quiet,
            exit,
            ..Printed::new(text(0), &text(self.typed))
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
        let text = plain(&raw);
        Self {
            answer: match answer.len() == raw.len() {
                true => text.clone(),
                false => plain(answer),
            },
            text,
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

    /// Everything it printed (of more than 256 KiB, the beginning and the
    /// end), one line per line, without colours or any other escape.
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
    /// (OSC 8), then from the text. Only one a person may be sent to is
    /// offered: `https`, or `http` on this computer, with no user name in
    /// it; that it is the provider's own, and has all it needs, is for
    /// `wanted` to say. One still arriving is not taken half, and one the CLI
    /// cut at the end of a line is offered joined. Its scheme comes in small
    /// letters.
    pub fn link(&self, wanted: impl Fn(&str) -> bool) -> Option<String> {
        osc8(&self.raw)
            .into_iter()
            .map(str::to_string)
            .chain(links(&self.text, self.whole).0)
            .map(lower_scheme)
            .find(|link| is_page(link) && wanted(link))
    }

    /// Where a link begins that may still go on.
    pub(crate) fn arriving(&self) -> Option<usize> {
        links(&self.text, self.whole).1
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

/// Whether `link` is an address a person may be sent to: `https`, or `http`
/// on this computer, to a plain host and with no user name in it. Never
/// `file:`, `javascript:` or a CLI's own scheme.
pub(crate) fn is_page(link: &str) -> bool {
    let Some((scheme, rest)) = link.split_once("://") else {
        return false;
    };
    let secure = scheme.eq_ignore_ascii_case("https");
    if !secure && !scheme.eq_ignore_ascii_case("http") {
        return false;
    }
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let (host, port) = match authority.strip_prefix("[::1]") {
        Some(port) => ("[::1]", port),
        None => authority.split_at(authority.find(':').unwrap_or(authority.len())),
    };
    let here = matches!(host, "localhost" | "[::1]")
        || host
            .parse()
            .is_ok_and(|ip: std::net::Ipv4Addr| ip.is_loopback());
    let named = !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'));
    let port = port.is_empty()
        || port
            .strip_prefix(':')
            .is_some_and(|port| port.parse::<u16>().is_ok());
    link.chars().all(in_link) && port && (here || (secure && named))
}

fn in_link(c: char) -> bool {
    c.is_ascii_graphic()
        && !matches!(
            c,
            '"' | '\'' | '`' | '<' | '>' | '\\' | '^' | '{' | '|' | '}'
        )
}

/// A link's scheme is the same in any letters: an adapter compares one.
fn lower_scheme(mut link: String) -> String {
    let scheme = link.find("://").unwrap_or(0);
    link[..scheme].make_ascii_lowercase();
    link
}

/// The links in `text`, in order, and where one begins that may still go on;
/// `whole` when nothing more comes. One that looks cut at the end of its line
/// comes joined with the lines after it.
fn links(text: &str, whole: bool) -> (Vec<String>, Option<usize>) {
    let mut found = Vec::new();
    let mut arriving = None;
    let lines: Vec<&str> = text.split('\n').collect();
    let mut line_at = 0;
    for (at, line) in lines.iter().enumerate() {
        let here = line_at;
        line_at += line.len() + 1;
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
                    arriving = arriving.or(Some(here + start));
                    continue;
                }
                match rest_of(link, line, &lines[at + 1..], whole) {
                    Rest::None => found.push(tidy(link)),
                    Rest::More(rest) => found.push(tidy(&format!("{link}{rest}"))),
                    Rest::Arriving => arriving = arriving.or(Some(here + start)),
                }
            } else {
                found.push(tidy(link));
            }
        }
    }
    (found, arriving)
}

/// Where a link begins in `line`, from `from` on. In one pass: a CLI may print
/// thousands on one line.
fn next_link(line: &str, from: usize) -> Option<usize> {
    let line = line.as_bytes();
    (from..line.len()).find(|at| is_link(&line[*at..]))
}

/// Whether a link begins right here, in any letters.
fn is_link(text: &[u8]) -> bool {
    ["https://", "http://"].iter().any(|scheme| {
        let start = text.get(..scheme.len());
        start.is_some_and(|start| start.eq_ignore_ascii_case(scheme.as_bytes()))
    })
}

enum Rest {
    None,
    More(String),
    /// The line that may be its rest is not all there yet.
    Arriving,
}

/// The rest of a link that ends where `line` does, when a CLI cut it there:
/// one bare word on each of the next lines, as wide as the first one but for
/// the last. The lines alone don't prove it, so there has to be a sign: a
/// second full line, or a width CLIs wrap at and a rest no sentence has
/// ("Waiting" on the next line is no rest).
fn rest_of(link: &str, line: &str, after: &[&str], whole: bool) -> Rest {
    let columns = |line: &str| line.trim_end().chars().count();
    let width = columns(line);
    if width < WRAPPED_FROM || link.len() < WRAPPED_FROM / 2 {
        return Rest::None;
    }
    let mut rest = String::new();
    let mut full = false;
    let mut last = "";
    for (at, next) in after.iter().enumerate() {
        let word = next.trim();
        let bare = word.chars().all(in_link);
        if at + 1 == after.len() && !whole && bare {
            return Rest::Arriving;
        }
        let continues = bare
            && !word.is_empty()
            && !is_link(word.as_bytes())
            && !word.ends_with([':', '…'])
            && !word.ends_with("...")
            && !is_user_code(word)
            && columns(next) <= width;
        if !continues {
            break;
        }
        rest.push_str(word);
        // Nor would every line be read again for each before it.
        if rest.len() > LINK_MAX {
            return Rest::None;
        }
        last = word;
        if columns(next) < width {
            break;
        }
        full = true;
    }
    let cut = full || (WRAP_WIDTHS.contains(&width) && is_piece(last));
    match cut && !rest.is_empty() {
        true => Rest::More(rest),
        false => Rest::None,
    }
}

/// Whether `word` reads as a piece of a link's query rather than as a word.
fn is_piece(word: &str) -> bool {
    word.contains(|c: char| c.is_ascii_digit() || matches!(c, '%' | '&' | '=' | '_'))
        && !word.ends_with(['.', ',', ';', '!', '?', ')', ']'])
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
/// characters, without the `secrets` and without what a link carries (its
/// query, its fragment, a user name and password).
pub(crate) fn told(words: &str, secrets: &[String]) -> String {
    let mut words = plain(words);
    for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
        words = words.replace(secret.as_str(), "…");
    }
    let words: Vec<String> = words.split_whitespace().map(bare_link).collect();
    words.join(" ").chars().take(300).collect()
}

/// `word`, without what it carries when it is a link, also one written
/// without its scheme.
fn bare_link(word: &str) -> String {
    let at = word.find(['?', '#']).unwrap_or(word.len());
    let (page, carried) = word.split_at(at);
    let link = page.contains("://");
    let mut bare = match carried.len() > 1 && (link || page.contains(['/', '.'])) {
        true => format!("{page}{}…", &carried[..1]),
        false => word.to_string(),
    };
    if let Some(host) = page.find("://").map(|scheme| scheme + 3) {
        let end = page[host..].find('/').map_or(page.len(), |end| host + end);
        if let Some(user) = page[host..end].rfind('@') {
            bare.replace_range(host..host + user, "…");
        }
    }
    bare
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
    fn many_links_are_found_in_one_pass() {
        let began = std::time::Instant::now();
        let one_line = "HTTP://a.example ".repeat(KEPT / 17);
        let (found, _) = links(&one_line, true);
        assert_eq!((found.len(), &*found[0]), (KEPT / 17, "HTTP://a.example"));
        // Nor is every full line read again for each before it.
        let line = format!("xhttp://{}\n", "a".repeat(72));
        let lines = line.repeat(KEPT / line.len());
        assert_eq!(links(&lines, true).0.len(), KEPT / line.len());
        // Hundreds of times what it takes.
        assert!(began.elapsed() < std::time::Duration::from_secs(5));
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
    fn a_wrapped_link_that_comes_line_by_line_is_never_handed_out_cut() {
        for width in [72, 80] {
            let cut = LONG.as_bytes().chunks(width);
            let cut: Vec<&str> = cut.map(|line| std::str::from_utf8(line).unwrap()).collect();
            let mut screen = Screen::default();
            screen.push(b"Open this link:\r\n");
            let (last, full) = cut.split_last().unwrap();
            for line in full {
                screen.push(line.as_bytes());
                assert_eq!(any(&screen.printed(None, false)), None);
                screen.push(b"\r\n");
                assert_eq!(any(&screen.printed(None, false)), None, "after {line}");
            }
            // A line that isn't full ends it, and so does silence.
            screen.push(last.as_bytes());
            assert_eq!(any(&screen.printed(None, false)), None);
            assert_eq!(any(&screen.printed(None, true)).as_deref(), Some(LONG));
            screen.push(b"\r\n");
            assert_eq!(any(&screen.printed(None, false)).as_deref(), Some(LONG));
        }
    }

    #[test]
    fn one_word_after_a_link_is_not_its_rest() {
        // A width CLIs wrap at is no proof, and any other is none at all.
        for width in [72, 80, 83, 100] {
            let link = format!("https://a.example/{}", "x".repeat(width - 18));
            assert_eq!(link.len(), width);
            for word in ["Waiting", "Done", "DONE", "ok", "Ctrl-C", "y/N", "2."] {
                let printed = Printed::of(&format!("{link}\n{word}\n"));
                assert_eq!(any(&printed).as_deref(), Some(link.as_str()), "{word}");
            }
            let printed = Printed::of(&format!("{link}\nstate=7hQk2\n"));
            let joined = format!("{link}state=7hQk2");
            let expected = if width == 83 { &link } else { &joined };
            assert_eq!(any(&printed).as_ref(), Some(expected), "{width}");
        }
    }

    #[test]
    fn only_a_page_a_person_may_be_sent_to_is_offered() {
        for page in [
            "https://auth.example/device",
            "https://auth.example:8443?user_code=ABCD",
            "http://127.0.0.1:1455/callback",
            "http://localhost:8080",
            "http://[::1]:9000/x",
        ] {
            assert!(is_page(page), "{page}");
            assert_eq!(
                any(&Printed::of(&format!("{page}\n"))).as_deref(),
                Some(page)
            );
        }
        for other in [
            "http://auth.example/device",
            "http://127.0.0.1.example/",
            "https://auth.example@evil.example/",
            "https://ana:pw@auth.example/",
            "https://auth.example\\@evil.example/",
            "https://auth.example:port/",
            "https:///etc/passwd",
            "https://",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "javascript://auth.example/%0aalert(1)",
            "vscode://auth.example/device",
        ] {
            assert!(!is_page(other), "{other}");
            let linked = format!("\u{1b}]8;;{other}\u{7}Sign in\u{1b}]8;;\u{7}\n");
            assert_eq!(any(&Printed::of(&linked)), None, "{other}");
        }
    }

    #[test]
    fn a_scheme_is_the_same_in_any_letters() {
        let link = any(&Printed::of("Open HTTPS://A.example/Dev now\n"));
        assert_eq!(link.as_deref(), Some("https://A.example/Dev"));
        let linked = "\u{1b}]8;;Https://a.example/dev\u{7}Sign in\u{1b}]8;;\u{7}\n";
        let link = Printed::of(linked).link(|link| link == "https://a.example/dev");
        assert!(link.is_some());
        assert!(is_page("HTTP://127.0.0.1:1455/") && !is_page("FILE:///etc/passwd"));
    }

    #[test]
    fn where_a_link_may_go_on_is_told() {
        let arriving = |raw: &str| Printed::of(raw).arriving();
        assert_eq!(arriving("Open:\nhttps://a.example/dev"), Some(6));
        assert_eq!(arriving("Open:\nhttps://a.example/dev\n"), None);
        // A bare word in the next line may be its rest, until the line ends.
        assert_eq!(arriving(&format!("é {LONG}\n....")), Some(3));
        assert_eq!(arriving(&format!("é {LONG}\n....\n")), None);
        assert_eq!(Printed::of("https://a.example").ended(0).arriving(), None);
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
    fn of_a_flood_the_beginning_and_the_end_are_kept() {
        let mut screen = Screen::default();
        screen.push(b"Open https://acme.example/device\nWXYZ-1234\n");
        for _ in 0..40 {
            screen.push(&b"Waiting...\r".repeat(1000));
        }
        let printed = screen.printed(None, false);
        assert!(printed.text().len() <= KEPT);
        assert_eq!(
            any(&printed).as_deref(),
            Some("https://acme.example/device")
        );
        assert_eq!(printed.user_code().as_deref(), Some("WXYZ-1234"));
        screen.typed();
        screen.push(b"end");
        assert_eq!(screen.printed(None, false).answer(), "end");
        screen.push(&vec![b'x'; 2 * KEPT]);
        let printed = screen.printed(None, false);
        assert!(printed.text().starts_with("Open https://"));
        assert!(printed.answer().ends_with('x') && !printed.answer().contains("Open"));

        // With no line to end the beginning at, only the end.
        let mut screen = Screen::default();
        screen.push(&vec![b'x'; KEPT]);
        screen.typed();
        screen.push(b"end");
        let printed = screen.printed(None, false);
        assert_eq!((printed.text().len(), printed.answer()), (KEPT, "end"));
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
        for (words, read) in [
            (
                "at https://a.example/cb#token=1",
                "at https://a.example/cb#…",
            ),
            ("see acme.example/cb?code=1.", "see acme.example/cb?…"),
            (
                "via http://ana:pw@proxy.example:80/x",
                "via http://…@proxy.example:80/x",
            ),
            ("Continue? (y/N)", "Continue? (y/N)"),
            (
                "Is it https://a.example/dev?",
                "Is it https://a.example/dev?",
            ),
        ] {
            assert_eq!(told(words, &[]), read);
        }
    }
}
