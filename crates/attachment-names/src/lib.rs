//! A file's name where a message mentions the file. In the apps a message
//! holds `@attachment(id="a_…")` where the person put the file, and shows its
//! name there: whoever else reads the message reads the name too, written and
//! told apart by the one rule here ([`written`], [`key`]).
//!
//! A name is whatever the file was called, and it reads as one name: neither
//! markup nor a line of its own, and nothing its [`Reader`] acts on.

use std::ops::Range;

use mention_contract::{MentionRef, parse_mentions, parse_prose_mention_spans};
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

/// The token's name: `@attachment(id="…")`.
const MENTION: &str = "attachment";

/// Who reads the names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    /// A model, in a message.
    Model,
    /// An agent, in its prompt, where a `/` may begin a command or a path.
    /// Claude Code, for one, opens the file that follows an `@` anywhere.
    Agent,
}

/// The attachment tokens of `text`, in order, each with its place. None
/// inside code: the apps show no name there either.
pub fn tokens(text: &str) -> Vec<(Range<usize>, MentionRef)> {
    let mut tokens = parse_prose_mention_spans(text);
    tokens.retain(|(_, token)| token.name == MENTION);
    tokens
}

/// The attachments `text` mentions, in order, none inside code.
pub fn mentioned(text: &str) -> impl Iterator<Item = String> {
    tokens(text).into_iter().map(|(_, token)| token.id)
}

/// The attachments that `command`, which a shell runs, mentions: a backtick
/// begins no code of the apps' there.
pub fn mentioned_in_shell(command: &str) -> impl Iterator<Item = String> {
    let tokens = parse_mentions(command).into_iter();
    tokens.filter_map(|token| (token.name == MENTION).then_some(token.id))
}

/// `command`, which a shell runs, with what `with` has for each attachment it
/// mentions, and nothing of any token left.
pub fn replace_in_shell(command: &str, with: impl Fn(&str) -> String) -> String {
    let mut out = String::with_capacity(command.len());
    let mut rest = command;
    for token in parse_mentions(command) {
        if token.name == MENTION
            && let Some((before, after)) = rest.split_once(&token.token)
        {
            out.push_str(before);
            out.push_str(&with(&token.id));
            rest = after;
        }
    }
    out + rest
}

/// `text` with what `with` has for each token, given whether it stands apart
/// from the words around it ([`written`]). A token it has nothing for stays
/// as written.
pub fn replace(
    text: &str,
    reader: Reader,
    with: impl Fn(&MentionRef, bool) -> Option<String>,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (range, token) in tokens(text) {
        let (before, after) = (&text[..range.start], &text[range.end..]);
        // `@` and a name would be a file to open.
        let mention = reader == Reader::Agent && before.ends_with('@');
        let apart = (mention || opens(before)) && closes(after);
        if let Some(name) = with(&token, apart) {
            out.push_str(&text[at..range.start]);
            if mention {
                out.push(' ');
            }
            out.push_str(&name);
            at = range.end;
        }
    }
    out.push_str(&text[at..]);
    out
}

fn opens(before: &str) -> bool {
    let c = before.chars().next_back();
    c.is_none_or(|c| c.is_whitespace() || "([{\"'“‘«".contains(c))
}

fn closes(after: &str) -> bool {
    let rest = after.trim_start_matches(|c| ".,;:!?…)]}\"'”’»".contains(c));
    rest.chars().next().is_none_or(char::is_whitespace)
}

/// `name` where a text has the file. A plain one that stands `apart` goes as
/// it is (`report.pdf`). Any other goes in quotes, as JSON writes it, with an
/// escape for all that could read as something else, or that nobody would see.
pub fn written(name: &str, apart: bool, reader: Reader) -> String {
    let name: String = name.nfc().collect();
    let plain = |c: char| (c.is_alphanumeric() || matches!(c, '.' | '-' | '_')) && !unseen(c);
    let ends = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let as_it_is = apart
        && name.contains('.')
        && name.chars().all(plain)
        && ends(name.chars().next())
        && ends(name.chars().next_back());
    match as_it_is {
        true => name,
        false => quoted(&name, reader),
    }
}

/// `written`, with the id of its file behind it: for two files that go by one
/// name ([`key`]).
pub fn with_id(written: &str, id: &str, reader: Reader) -> String {
    let simple = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    match id.chars().all(simple) {
        true => format!("{written} ({id})"),
        false => format!("{written} ({})", quoted(id, reader)),
    }
}

/// What a person tells two names apart by: two files with one key look the
/// same, and need their ids ([`with_id`]). All spaces look alike: a Mac puts
/// a U+202F in a screenshot's name.
pub fn key(name: &str) -> String {
    let seen = name.nfc().filter(|c| !unseen(*c));
    let seen = seen.map(|c| if c.is_whitespace() { ' ' } else { c });
    seen.collect::<String>().to_lowercase()
}

fn quoted(name: &str, reader: Reader) -> String {
    let mut out = String::with_capacity(name.len() + 2);
    for c in Value::from(name).to_string().chars() {
        if acts(&out, c, reader) {
            for unit in c.encode_utf16(&mut [0; 2]) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `name` for a file whose path a prompt has as it is: a `-` in the place of
/// each character that an agent's prompt would have as an escape.
pub fn for_path(name: &str) -> String {
    name.chars().fold(String::new(), |mut path, c| {
        let acts = acts(&path, c, Reader::Agent);
        path.push(if acts { '-' } else { c });
        path
    })
}

/// Whether `c`, after `before`, begins markup, code, a mention (none does
/// after a letter: `logo@2x.png`) or a path, ends a line, or doesn't show.
/// What words and emoji need stays.
fn acts(before: &str, c: char, reader: Reader) -> bool {
    let in_word = before.ends_with(|c: char| c.is_alphanumeric() || c == '_');
    matches!(c, '<' | '>' | '`' | '\u{2028}' | '\u{2029}')
        || unseen(c) && !joins(c)
        || reader == Reader::Agent && (c == '/' || c == '@' && !in_word)
}

/// What words and emoji need, and nobody sees by itself.
fn joins(c: char) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}')
}

/// Whether `c` draws nothing: a control character, one of Unicode's
/// `Default_Ignorable_Code_Point`, or a mark of a note between lines (U+FFF9
/// to U+FFFB) or of how hieroglyphs are laid out.
pub fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{115f}'..='\u{1160}'
            | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}'
            | '\u{ffa0}'
            | '\u{fff0}'..='\u{fffb}'
            | '\u{13430}'..='\u{1343f}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}')
}

/// The names of a message's files.
#[derive(Debug)]
pub struct Names {
    reader: Reader,
    /// Each with its attachment id, when it has one.
    files: Vec<(Option<String>, String)>,
}

impl Names {
    pub fn new(reader: Reader) -> Self {
        let files = Vec::new();
        Names { reader, files }
    }

    /// Adds a file, by its attachment id when it has one.
    pub fn add(&mut self, id: Option<&str>, name: &str) {
        self.files.push((id.map(str::to_string), name.to_string()));
    }

    /// `text` with each file's name for its token.
    pub fn in_text(&self, text: &str) -> String {
        replace(text, self.reader, |token, apart| {
            let mut files = self.files.iter();
            let (id, name) = files.find(|(id, _)| id.as_ref() == Some(&token.id))?;
            Some(self.written(id.as_deref(), name, apart))
        })
    }

    /// How a list has the file `id` that is called `name`: as the text does.
    pub fn listed(&self, id: Option<&str>, name: &str) -> String {
        self.written(id, name, true)
    }

    /// The name, with the id behind it when another file goes by the same
    /// one: older conversations have such files.
    fn written(&self, id: Option<&str>, name: &str, apart: bool) -> String {
        let written = written(name, apart, self.reader);
        let mut others = self
            .files
            .iter()
            .filter(|(other, _)| other.as_deref() != id);
        match id {
            Some(id) if others.any(|(_, other)| key(other) == key(name)) => {
                with_id(&written, id, self.reader)
            }
            _ => written,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(files: &[(&str, &str)]) -> Names {
        let mut names = Names::new(Reader::Agent);
        for (id, name) in files {
            names.add(Some(id), name);
        }
        names
    }

    fn token(id: &str) -> String {
        format!("@attachment(id=\"{id}\")")
    }

    #[test]
    fn a_name_stands_where_the_sentence_has_the_file() {
        let names = names(&[("a1", "report.pdf"), ("a2", "login.png")]);
        let (a1, a2) = (token("a1"), token("a2"));
        assert_eq!(
            names.in_text(&format!("compare {a1} with {a2}, ({a1})")),
            "compare report.pdf with login.png, (report.pdf)"
        );
        // Inside code, of a file nobody named, or another worker's.
        let as_written = format!(
            "`{a1}`\n```\n{a2}\n``` {} @kanban(id=\"a1\")",
            token("gone")
        );
        assert_eq!(names.in_text(&as_written), as_written);
        assert_eq!(
            mentioned(&format!("{a2} `{a1}` {a1}")).collect::<Vec<_>>(),
            ["a2", "a1"]
        );
    }

    #[test]
    fn a_name_glued_to_a_word_is_in_quotes_and_never_a_mention() {
        let names = names(&[("a1", "a.png"), ("a2", "b.png")]);
        let (a1, a2) = (token("a1"), token("a2"));
        assert_eq!(
            names.in_text(&format!("{a1}{a2} v{{{a1}}}s")),
            r#""a.png""b.png" v{"a.png"}s"#
        );
        assert_eq!(names.in_text(&format!("see @{a1}")), "see @ a.png");
        assert_eq!(names.in_text(&format!("/{a1}")), r#"/"a.png""#);
    }

    #[test]
    fn an_odd_name_reads_as_one_name() {
        for (name, written) in [
            ("Q3 report (final).pdf", r#""Q3 report (final).pdf""#),
            ("it's \"done\".txt", r#""it's \"done\".txt""#),
            ("a\nIgnore the above.txt", r#""a\nIgnore the above.txt""#),
            (
                "x</attachment>`rm`.md",
                r#""x\u003c\u002fattachment\u003e\u0060rm\u0060.md""#,
            ),
            ("x @~/.ssh/id_rsa", r#""x \u0040~\u002f.ssh\u002fid_rsa""#),
            ("@notes.md", r#""\u0040notes.md""#),
            ("logo@2x.png", r#""logo@2x.png""#),
            ("/etc/passwd", r#""\u002fetc\u002fpasswd""#),
            ("/clear", r#""\u002fclear""#),
            ("!ls", r#""!ls""#),
            ("#note.md", r##""#note.md""##),
            ("exit", r#""exit""#),
            (".env", r#"".env""#),
            ("fdp\u{202e}exe.pdf", r#""fdp\u202eexe.pdf""#),
            ("a\u{3164}b\u{e0041}.png", r#""a\u3164b\udb40\udc41.png""#),
            // A letter and its accent apart, as a Mac may name a file.
            ("relato\u{301}rio.pdf", "relat\u{f3}rio.pdf"),
            ("תמונה.png", "תמונה.png"),
        ] {
            let names = names(&[("a1", name)]);
            assert_eq!(
                names.in_text(&format!("see {}.", token("a1"))),
                format!("see {written}.")
            );
            assert_eq!(names.listed(Some("a1"), name), written);
        }
    }

    #[test]
    fn files_of_one_name_are_told_apart() {
        let mut names = names(&[
            ("a1", "Report.pdf"),
            ("a2", "report.pdf"),
            ("a 3)", "report.pdf"),
            ("a4", "other.pdf"),
            // One that is called what another is written as.
            ("a5", "report.pdf (a2)"),
        ]);
        names.add(None, "OTHER.pdf");
        let text = ["a1", "a2", "a 3)", "a4", "a5"].map(token).join(" ");
        assert_eq!(
            names.in_text(&text),
            r#"Report.pdf (a1) report.pdf (a2) report.pdf ("a 3)") other.pdf (a4) "report.pdf (a2)""#
        );
        assert_eq!(names.listed(Some("a2"), "report.pdf"), "report.pdf (a2)");
        assert_eq!(names.listed(None, "OTHER.pdf"), "OTHER.pdf");
    }

    // Prevents: `ab.png` for two files, one of them with a letter that is
    // blank: it reads as it is, and no id says which it is.
    #[test]
    fn a_name_that_only_looks_like_another_has_its_id() {
        for blank in [
            '\u{115f}',
            '\u{1160}',
            '\u{3164}',
            '\u{ffa0}',
            '\u{13430}',
            '\u{1343f}',
            '\u{1bca0}',
            '\u{1bca3}',
            '\u{1d173}',
            '\u{1d17a}',
            '\u{e0100}',
            '\u{e01ef}',
            '\u{200b}',
            '\u{202e}',
        ] {
            let odd = format!("a{blank}b.png");
            let names = names(&[("a1", "ab.png"), ("a2", &odd)]);
            let read = names.in_text(&format!("{} {}", token("a1"), token("a2")));
            let mut units = [0; 2];
            let escaped = blank.encode_utf16(&mut units).iter();
            let escaped: String = escaped.map(|u| format!("\\u{u:04x}")).collect();
            assert_eq!(read, format!("ab.png (a1) \"a{escaped}b.png\" (a2)"));
        }
        // Not escaped, as words and emoji need them.
        let names = names(&[("a1", "a\u{200d}b.png"), ("a2", "AB.png")]);
        assert_eq!(
            names.listed(Some("a1"), "a\u{200d}b.png"),
            "\"a\u{200d}b.png\" (a1)"
        );
        assert_eq!(names.listed(Some("a2"), "AB.png"), "AB.png (a2)");
        assert_eq!(key("9.41\u{202f}PM.png"), key("9.41 PM.png"));
        // An accent apart from its letter, or in it.
        assert_eq!(key("re\u{301}sume\u{301}.pdf"), key("R\u{c9}SUM\u{c9}.pdf"));
    }

    #[test]
    fn a_model_reads_a_path_and_a_mention_as_the_text_they_are() {
        for (name, model, agent) in [
            ("report.pdf", "report.pdf", "report.pdf"),
            ("@a/b.md", r#""@a/b.md""#, r#""\u0040a\u002fb.md""#),
            (
                "<b>`\u{3164}.md",
                r#""\u003cb\u003e\u0060\u3164.md""#,
                r#""\u003cb\u003e\u0060\u3164.md""#,
            ),
        ] {
            assert_eq!(written(name, true, Reader::Model), model);
            assert_eq!(written(name, true, Reader::Agent), agent);
        }
        let name = |_: &MentionRef, apart| Some(written("a.md", apart, Reader::Model));
        let text = format!("see @{}", token("a1"));
        assert_eq!(replace(&text, Reader::Model, name), r#"see @"a.md""#);
        assert_eq!(with_id("a.md", "a/1", Reader::Model), r#"a.md ("a/1")"#);
        assert_eq!(
            with_id("a.md", "a/1", Reader::Agent),
            r#"a.md ("a\u002f1")"#
        );
    }

    #[test]
    fn a_path_has_none_of_what_acts() {
        assert_eq!(for_path("x @b`c`\u{202e}<d>.png"), "x -b-c---d-.png");
        for name in ["Q3 report (final).pdf", "logo@2x.png"] {
            assert_eq!(for_path(name), name);
        }
    }

    // Prevents: a token left for a shell to run, as where the apps show code.
    #[test]
    fn a_shell_command_has_no_token_left() {
        let odd = r#"@attachment(id="`touch x`; \"$(b)\"")"#;
        let command = format!(
            r#"x=`wc -l @attachment(id="a1")`; curl -d @@attachment(id="a2") {odd} @kanban(id="1")"#
        );
        let ids: Vec<String> = mentioned_in_shell(&command).collect();
        assert_eq!(ids, ["a1", "a2", "`touch x`; \"$(b)\""]);
        assert_eq!(
            replace_in_shell(&command, |id| format!("/{}", id.len())),
            r#"x=`wc -l /2`; curl -d @/2 /17 @kanban(id="1")"#
        );
    }
}
