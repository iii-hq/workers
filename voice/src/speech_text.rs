//! Prepare speech text without interpreting formatting as spoken punctuation.
//! A Markdown parser, rather than deleting every `*`/`_`, preserves literal
//! symbols, escaped characters and inline code. Nothing is rendered or fetched.
//! A bare link and a path are said by their names (`spoken_names`).

use std::ops::Range;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::call::sentences::reference;
use crate::spoken_names::{Letter, may_change, shorten};

/// Input syntax, independent of the voice/language/backend selected for TTS.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextFormat {
    /// Read the text content, omitting Markdown markup and fenced code blocks.
    #[default]
    Markdown,
    /// Already-rendered selections or text whose symbols should remain literal.
    Plain,
}

/// Normalize before applying the speech limit, so formatting and hidden link
/// destinations cannot consume the character budget or leave half a delimiter.
pub fn prepare(text: &str, format: TextFormat, max_chars: usize) -> Result<String, String> {
    match format {
        TextFormat::Plain => crate::tts::clip_text(text, max_chars),
        TextFormat::Markdown => crate::tts::clip_text(&markdown_text(text), max_chars),
    }
}

/// What of a message is read beside its sentences.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reads {
    /// Blocks of code.
    pub code: bool,
    pub tables: bool,
    /// The site of an address that is written out. A link's own words are always read.
    pub links: bool,
    /// The most letters of a sentence that are read before its end is there: the
    /// clips of the page (`speechChunks` in `voice/ui/src/lib/streaming-speech.ts`).
    pub phrase: usize,
}

/// See [`Reads::phrase`].
pub const PHRASE: usize = 240;

impl Default for Reads {
    fn default() -> Self {
        Self {
            code: false,
            tables: true,
            links: true,
            phrase: PHRASE,
        }
    }
}

/// [`streaming_text_of`] what is read when nobody says otherwise.
pub fn streaming_text(text: &str, complete: bool) -> String {
    streaming_text_of(text, complete, Reads::default())
}

/// Reparse the full snapshot so code fences, tables and reference links retain
/// their context. Literal syntax the parser cannot yet resolve is held back:
/// deleting markers blindly would speak partial destinations or change symbols.
pub fn streaming_text_of(text: &str, complete: bool, reads: Reads) -> String {
    if complete {
        let prose = shorten(letters(text, reads, |_| true), reads.links, |_| false);
        return spoken(prose).trim_end().to_string();
    }
    let mut end = text.len();
    for (event, range) in Parser::new_ext(text, markdown_options()).into_offset_iter() {
        if let Event::Text(value) = event {
            let raw = &text[range.clone()];
            if raw == value.as_ref()
                && let Some(offset) = raw.find(['*', '_', '~', '`', '[', '<', '&', '|'])
            {
                end = range.start + offset;
                break;
            }
        }
    }
    let text = &text[..end];
    let ends = text.ends_with(char::is_whitespace);
    let mut letters = letters(text, reads, |_| true);
    hold_back(&mut letters, text);
    let mut prose = spoken(shorten(letters, reads.links, |_| false));
    if !prose.is_empty() && ends {
        prose.push(' ');
    }
    prose
}

/// Take the last word of `text` away while it is half a link or a path: what is
/// said of it is not known yet. What comes behind it without a sound, such as a
/// block of code, shows that it is whole.
fn hold_back(letters: &mut Vec<Letter>, text: &str) {
    let last = letters.last().map_or(0, |(_, at, _)| *at);
    if text[last..].contains(char::is_whitespace) {
        return;
    }
    let from = letters.iter().rposition(|(c, ..)| c.is_whitespace());
    let from = from.map_or(0, |at| at + 1);
    let word: String = letters[from..].iter().map(|(c, ..)| *c).collect();
    if may_change(&word) {
        letters.truncate(from);
    }
}

fn spoken(prose: Prose) -> String {
    prose.into_iter().map(|(c, _)| c).collect()
}

/// Prose, each character with the byte of the message it stands at.
pub type Prose = Vec<(char, usize)>;

/// What of a message that still grows can be read, for a reader that says each
/// sentence once. [`streaming_text`] waits while a mark may become Markdown,
/// and a bare `[` may until the message ends; this one waits only while the
/// mark can change the sentence it is in. Markup that nobody closed by then is
/// left out: it closes later, and has no sound either way. A place in the code,
/// `src/sync.ts:42`, stays whole: who reads it shows it.
pub fn growing(text: &str, complete: bool) -> Prose {
    let text = if complete {
        text
    } else {
        &text[..first_unsure(text)]
    };
    let labels = labels(text);
    let mut letters = letters(text, Reads::default(), |at| {
        !stray(text, at) && !labels.iter().any(|label| label.contains(&at))
    });
    if !complete {
        hold_back(&mut letters, text);
    }
    let mut prose = shorten(letters, true, |word| reference(word).is_some());
    if let Some((at, c)) = text.char_indices().next_back()
        && !complete
        && c.is_whitespace()
        && !prose.is_empty()
    {
        prose.push((' ', at));
    }
    prose
}

/// Letters after a mark that cannot matter to it any more.
const UNSURE: usize = 80;

/// The first mark of `text` that what comes next may still make Markdown of,
/// in the sentence that is being written.
fn first_unsure(text: &str) -> usize {
    let mut block = 0usize;
    for (event, range) in Parser::new_ext(text, markdown_options()).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock) => block += 1,
            Event::End(TagEnd::CodeBlock | TagEnd::HtmlBlock) => block -= 1,
            Event::Text(value) if block == 0 && text[range.clone()] == *value => {
                let mut marks = text[range.clone()]
                    .char_indices()
                    .map(|(at, mark)| (range.start + at, mark));
                if let Some((at, _)) = marks.find(|(at, mark)| unsure(text, *at, *mark)) {
                    return at;
                }
            }
            _ => {}
        }
    }
    text.len()
}

/// Whether the literal `mark` at `at` may still become something else. What the
/// parser could settle it has: this is what it had too little text for.
fn unsure(text: &str, at: usize, mark: char) -> bool {
    let after = &text[at + mark.len_utf8()..];
    match mark {
        '*' | '_' | '~' | '`' => {
            let after = after.trim_start_matches(mark);
            after.is_empty() || (opens(text, at, mark) && in_sentence(after))
        }
        '[' => {
            let Some(next) = closed(after, '[', ']') else {
                return in_sentence(after);
            };
            match next.chars().next() {
                None => true,
                // Half an address is never read, however long it is.
                Some('(') if closed(&next[1..], '(', ')').is_none() => next
                    .find(char::is_whitespace)
                    .is_none_or(|title| in_sentence(&next[title..])),
                Some('[' | ':') => in_sentence(next),
                _ => false,
            }
        }
        '<' => {
            let tag = |c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?');
            after.is_empty()
                || (after.starts_with(tag) && !after.contains('>') && in_sentence(after))
        }
        '&' => after.len() < 32 && after.chars().all(|c| c.is_ascii_alphanumeric() || c == '#'),
        // The line below makes a table of this one.
        '|' => match after.split_once('\n') {
            None => in_sentence(after),
            Some((_, below)) => {
                !below.contains('\n') && below.chars().all(|c| matches!(c, '|' | ':' | '-' | ' '))
            }
        },
        _ => false,
    }
}

/// How many letters of `cell`, the first of a table in `text`, are whole
/// sentences: they were read before anything showed that it is a table, and what
/// was read stays the beginning.
fn said_before_table(text: &str, cell: &[Letter]) -> usize {
    let gap = |index: usize| match cell.get(index + 1) {
        Some((next, ..)) => next.is_whitespace(),
        // The space before the bar is no part of the cell; a mark may close first.
        None => {
            let (c, at, _) = cell[index];
            let after = text.get(at + c.len_utf8()..).unwrap_or_default();
            after
                .trim_start_matches(['*', '_', '~', '`'])
                .starts_with(char::is_whitespace)
        }
    };
    let ends = |index: &usize| ends_sentence(cell[*index].0) && gap(*index);
    (0..cell.len()).rev().find(ends).map_or(0, |last| last + 1)
}

/// Whether the sentence at the end of `output` is so long that a part of it may
/// have been read already. What has no full stop goes on with what follows it.
fn is_read_in_part(output: &[Letter], phrase: usize) -> bool {
    let ends = |pair: &[Letter]| {
        // As the page looks for them: `…` is none.
        ends_sentence(pair[0].0) && pair[0].0 != '…' && pair[1].0.is_whitespace()
    };
    let begins = output.windows(2).rposition(ends).map_or(0, |at| at + 1);
    output.len() - begins >= phrase
}

/// What follows the bracket that closes the one `after` stands behind.
fn closed(after: &str, open: char, close: char) -> Option<&str> {
    let mut depth = 1;
    after.char_indices().find_map(|(at, c)| {
        depth += i32::from(c == open) - i32::from(c == close);
        (depth == 0).then(|| &after[at + c.len_utf8()..])
    })
}

/// Whether `after` goes on with the sentence of the mark before it, and has not
/// gone on for long.
fn in_sentence(after: &str) -> bool {
    let mut letters = after.chars().take(UNSURE).peekable();
    let mut count = 0;
    while let Some(c) = letters.next() {
        count += 1;
        let gap = letters.peek().is_some_and(|next| next.is_whitespace());
        if gap && (ends_sentence(c) || c == '\n') {
            return false;
        }
    }
    count < UNSURE
}

/// Whether a sentence ends with `c`, when a space follows.
pub fn ends_sentence(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '。' | '！' | '？' | '…')
}

/// Whether the run of `mark` around `at` stands where emphasis or code begins:
/// not in `2 * 3`, `5*3` or `snake_case`.
fn opens(text: &str, at: usize, mark: char) -> bool {
    let before = text[..at].trim_end_matches(mark).chars().next_back();
    let after = text[at..].trim_start_matches(mark).chars().next();
    mark == '`'
        || (before.is_none_or(|c| !c.is_alphanumeric())
            && after.is_some_and(|c| !c.is_whitespace()))
}

/// Whether the character at `at` is markup that stayed open, or the mark of a
/// footnote: they have no sound.
fn stray(text: &str, at: usize) -> bool {
    let mark = text[at..].chars().next().unwrap_or(' ');
    let run = |mark| {
        let before = text[..at].len() - text[..at].trim_end_matches(mark).len();
        before + text[at..].len() - text[at..].trim_start_matches(mark).len()
    };
    let note = || {
        const LONGEST: usize = 40;
        let near = text.floor_char_boundary(at.saturating_sub(LONGEST));
        let open = near + text[near..].get(..at - near + 2)?.rfind("[^")?;
        let label = text[open..].split_once(']')?.0;
        let short = label.len() < LONGEST && !label.contains(char::is_whitespace);
        (short && at <= open + label.len()).then_some(())
    };
    match mark {
        '`' => true,
        '*' | '_' => opens(text, at, mark),
        '~' => run('~') > 1 && opens(text, at, mark),
        _ => note().is_some(),
    }
}

/// The characters of inline code, each with its place in `range` of `text`. A
/// line that is broken there is a space, and the marks of the list or quote it
/// is in come before what follows.
fn code(value: &str, text: &str, range: Range<usize>) -> Vec<Letter> {
    let raw = &text[range.clone()];
    let mut from = raw.len() - raw.trim_start_matches('`').len();
    let place = |c: char| {
        let is_it = |raw: char| raw == c || (c == ' ' && matches!(raw, '\n' | '\r'));
        let start = from + raw[from..].find(is_it).unwrap_or(0);
        let found = raw[start..].chars().next().filter(|raw| is_it(*raw));
        from = start + found.map_or(0, char::len_utf8);
        (c, range.start + start, true)
    };
    value.chars().map(place).collect()
}

/// What has no sound in the links whose address the message gives at its end,
/// `[text][label]`: the brackets and the label. Not in `m[0][1]`, nor when two
/// places in the code or two notes, `[1][2]`, stand together.
fn labels(text: &str) -> Vec<Range<usize>> {
    let mut silent = Vec::new();
    for (close, _) in text.match_indices("][") {
        let label = &text[close + 2..];
        let Some(len) = label.find([']', '[', ':', '\n']) else {
            continue;
        };
        let mut depth = 1;
        let open = text[..close].char_indices().rev().find(|(_, c)| {
            depth += i32::from(*c == ']') - i32::from(*c == '[');
            depth == 0
        });
        let numbered = |open: usize| {
            let text = &text[open + 1..close];
            !text.is_empty() && text.chars().all(|c| c.is_ascii_digit())
        };
        if let Some((open, _)) = open
            && label[len..].starts_with(']')
            && !numbered(open)
            && !text[..open].ends_with(|c: char| c.is_alphanumeric() || c == ']')
        {
            silent.push(open..open + 1);
            silent.push(close..close + 2 + len + 1);
        }
    }
    silent
}

fn markdown_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
}

/// Extract visible prose. Keep link labels, image alt text and inline-code
/// content; omit destinations, block code, raw HTML blocks and footnote bodies.
fn markdown_text(text: &str) -> String {
    streaming_text(text, true)
}

/// The visible prose of `text`, without the literal characters `keeps` refuses.
fn letters(text: &str, reads: Reads, keeps: impl Fn(usize) -> bool) -> Vec<Letter> {
    let options = markdown_options();
    let mut output: Vec<Letter> = Vec::new();
    let mut suppressed = 0usize;
    // Where the first cell begins of a table that is left out.
    let mut first_cell = None;
    for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
        if suppressed > 0 {
            match event {
                Event::Start(_) => suppressed += 1,
                Event::End(_) => suppressed -= 1,
                _ => {}
            }
            continue;
        }
        match event {
            Event::Start(Tag::CodeBlock(_)) if reads.code => {
                output.push((' ', range.start, false));
            }
            Event::Start(Tag::Table(_)) if !reads.tables => {
                output.push((' ', range.start, false));
                // One that begins with a bar was held back from the start.
                if text[range].trim_start().starts_with('|') {
                    suppressed = 1;
                } else {
                    first_cell = Some(output.len());
                }
            }
            Event::End(TagEnd::TableCell) if first_cell.is_some() => {
                let from = first_cell.take().unwrap_or_default();
                if !is_read_in_part(&output, reads.phrase) {
                    output.truncate(from + said_before_table(text, &output[from..]));
                }
                output.push((' ', range.end, false));
                // Its row and the table are still open.
                suppressed = 2;
            }
            Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock | Tag::FootnoteDefinition(_)) => {
                output.push((' ', range.start, false));
                suppressed = 1;
            }
            Event::Text(value) if text[range.clone()] == *value => {
                let literal = value
                    .char_indices()
                    .map(|(at, c)| (c, range.start + at, false));
                output.extend(literal.filter(|(_, at, _)| keeps(*at)));
            }
            Event::Text(value) => output.extend(value.chars().map(|c| (c, range.start, false))),
            Event::Code(value) => output.extend(code(&value, text, range)),
            Event::SoftBreak | Event::HardBreak | Event::Rule => {
                output.push((' ', range.start, false))
            }
            Event::End(
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::BlockQuote(_)
                | TagEnd::Item
                | TagEnd::List(_)
                | TagEnd::TableCell
                | TagEnd::TableHead
                | TagEnd::TableRow
                | TagEnd::Table
                | TagEnd::CodeBlock,
            ) => output.push((' ', range.end, false)),
            Event::InlineHtml(tag)
                if matches!(
                    tag.to_ascii_lowercase().as_str(),
                    "<br>" | "<br/>" | "<br />" | "<hr>" | "<hr/>" | "<hr />"
                ) =>
            {
                output.push((' ', range.start, false))
            }
            _ => {}
        }
    }
    // One space for each stretch of them, and none at the ends.
    let mut prose: Vec<Letter> = Vec::with_capacity(output.len());
    for (c, at, code) in output {
        if !c.is_whitespace() {
            prose.push((c, at, code));
        } else if prose.last().is_some_and(|(last, ..)| *last != ' ') {
            prose.push((' ', at, code));
        }
    }
    prose.pop_if(|(last, ..)| *last == ' ');
    prose
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_waits_for_unfinished_syntax_and_keeps_code_context() {
        assert_eq!(streaming_text("Olá. **Texto", false), "Olá. ");
        assert_eq!(
            streaming_text("Olá. **Texto pronto.** Depois", false),
            "Olá. Texto pronto. Depois"
        );
        assert_eq!(streaming_text("Veja [o link](https://exam", false), "Veja ");
        assert_eq!(streaming_text("Veja https://github.com/ac", false), "Veja ");
        assert_eq!(
            streaming_text("Abri src/sync/retry.ts ", false),
            "Abri retry.ts "
        );
        assert_eq!(
            streaming_text("Veja [o link](https://example.test). Fim", false),
            "Veja o link. Fim"
        );
        assert_eq!(
            streaming_text("Antes.\n\n```rs\nsegredo.\n", false),
            "Antes. "
        );
        assert_eq!(
            streaming_text("2 * 3 e snake_case", true),
            "2 * 3 e snake_case"
        );
    }

    #[test]
    fn code_tables_and_addresses_are_read_or_left_out_as_asked() {
        let text = "See https://github.com/acme/shop or [the list](https://example.test/l).\n\n\
                    ```sh\nnpm test\n```\n\n| Tree | Count |\n| --- | --- |\n| Pear | 3 |\n\nDone.";
        let all = Reads {
            code: true,
            ..Reads::default()
        };
        let none = Reads {
            code: false,
            tables: false,
            links: false,
            phrase: PHRASE,
        };
        for (reads, prose) in [
            (
                Reads::default(),
                "See github.com or the list. Tree Count Pear 3 Done.",
            ),
            (
                all,
                "See github.com or the list. npm test Tree Count Pear 3 Done.",
            ),
            (none, "See or the list. Done."),
        ] {
            assert_eq!(streaming_text_of(text, true, reads), prose, "{reads:?}");
            // The words that are whole while it is written stay, whatever comes
            // behind them: nobody reads the one that is still written.
            for at in (0..text.len()).filter(|at| text.is_char_boundary(*at)) {
                let grown = streaming_text_of(&text[..at], false, reads);
                let whole = grown.rsplit_once(' ').map_or("", |(whole, _)| whole);
                assert!(prose.starts_with(whole), "{reads:?} {at}: {grown:?}");
            }
        }
    }

    #[test]
    fn a_sentence_read_before_it_became_a_table_stays() {
        let none = Reads {
            tables: false,
            ..Reads::default()
        };
        let table = "Nr. | Name\n--- | ---\n1 | Pear\n\nDone.";
        assert_eq!(streaming_text_of("Nr. ", false, none), "Nr. ");
        assert_eq!(streaming_text_of("Nr. | Na", false, none), "Nr. ");
        assert_eq!(streaming_text_of(table, true, none), "Nr. Done.");
        let piped = "| Nr. | Name |\n| --- | --- |\n| 1 | Pear |\n\nDone.";
        assert_eq!(streaming_text_of(piped, true, none), "Done.");
        // What was read is the text of the cell, not its marks.
        let marked = "**Hello.** You `there.` | Name\n--- | ---\n1 | Pear\n\nDone.";
        assert_eq!(streaming_text_of("**Hello.** ", false, none), "Hello. ");
        assert_eq!(
            streaming_text_of(marked, true, none),
            "Hello. You there. Done."
        );
        let unread = "Hello.|Name\n--- | ---\n1 | Pear\n\nDone.";
        assert_eq!(streaming_text_of(unread, true, none), "Done.");
    }

    /// What the page has read of `text`: `speechChunks`, without its clips.
    fn read_by_the_page(text: &str, phrase: usize) -> usize {
        let text: Vec<char> = text.chars().collect();
        let mut read = 0;
        while read < text.len() {
            let rest = &text[read..];
            let sentence = (1..rest.len().min(phrase + 1))
                .find(|at| ".!?。！？".contains(rest[at - 1]) && rest[*at] == ' ');
            let part = || (1..=phrase).rev().find(|at| rest[*at].is_whitespace());
            match sentence {
                Some(at) => read += at,
                None if rest.len() > phrase => read += part().unwrap_or(phrase),
                None => break,
            }
        }
        read
    }

    #[test]
    fn a_long_sentence_read_in_part_before_it_became_a_table_stays() {
        let long = "one two three ".repeat(20);
        for (phrase, before, cell) in [
            (PHRASE, "", long.as_str()),
            // What comes before has no full stop: the page reads on into the cell.
            (PHRASE, &long[..230], "Name of the tree "),
            (20, "", "Name of the tree and its place "),
            (PHRASE, "Yes. ", "Name "),
        ] {
            let none = Reads {
                tables: false,
                phrase,
                ..Reads::default()
            };
            let before = if before.is_empty() {
                String::new()
            } else {
                format!("{before}\n\n")
            };
            let text = format!("{before}{cell}| Place\n--- | ---\nPear | Hill\n\nDone.");
            let mut read = String::new();
            for at in (0..=text.len()).filter(|at| text.is_char_boundary(*at)) {
                let grown = streaming_text_of(&text[..at], at == text.len(), none);
                assert!(grown.starts_with(&read), "{at}: {grown:?} after {read:?}");
                let more: Vec<char> = grown.chars().skip(read.chars().count()).collect();
                let more: String = more.into_iter().collect();
                read.extend(more.chars().take(read_by_the_page(&more, phrase)));
            }
        }
    }

    #[test]
    fn no_address_is_read_when_addresses_are_not() {
        let none = Reads {
            links: false,
            ..Reads::default()
        };
        for address in [
            "https://github.com/acme/shop",
            "github.com/acme/shop",
            "git@github.com:acme/shop.git",
        ] {
            let text = format!("See {address} now.");
            assert_eq!(streaming_text_of(&text, true, none), "See now.", "{text}");
            let read = streaming_text(&text, true);
            assert_eq!(read, "See github.com now.", "{text}");
        }
        // The name of a file is none.
        let file = "See src/sync/retry.ts now.";
        assert_eq!(
            streaming_text_of(file, true, none),
            streaming_text(file, true)
        );
    }

    fn spoken(text: &str) -> String {
        prepare(text, TextFormat::Markdown, 4000).unwrap()
    }

    #[test]
    fn streaming_holds_ambiguous_tables_and_resolves_reference_links() {
        assert_eq!(streaming_text("| Modelo | Voz |", false), "");
        assert_eq!(
            streaming_text(
                "| Modelo | Voz |\n| --- | --- |\n| Local | Faber |\n",
                false
            ),
            "Modelo Voz Local Faber "
        );
        assert_eq!(streaming_text("Leia [aqui][ref].\n", false), "Leia ");
        assert_eq!(
            streaming_text("Leia [aqui][ref].\n\n[ref]: https://example.test\n", false),
            "Leia aqui. "
        );
        assert_eq!(streaming_text("A &amp", false), "A ");
        assert_eq!(streaming_text("A &amp; B. ", false), "A & B. ");
    }

    /// The reader has queued it, and stops when it goes.
    #[test]
    fn a_word_that_ended_stays_when_something_without_a_sound_comes_behind_it() {
        for whole in ["Abri src/a.rs.", "Veja https://github.com/acme/shop."] {
            let said = markdown_text(whole);
            for behind in ["\n\n```rs\nlet x = 1", "\n\n```", " <!-- a", "\n\n- **b"] {
                let text = format!("{whole}{behind}");
                let text = |at: usize| &text[..at];
                for at in whole.len() + 1..=whole.len() + behind.len() {
                    let (streamed, grown) = (
                        streaming_text(text(at), false),
                        super::spoken(growing(text(at), false)),
                    );
                    assert!(streamed.starts_with(&said), "{:?}: {streamed:?}", text(at));
                    assert!(grown.starts_with(&said), "{:?}: {grown:?}", text(at));
                }
            }
            // It may go on.
            let half = &whole[..whole.len() - 1];
            assert!(!streaming_text(half, false).contains('.'), "{half}");
        }
    }

    #[test]
    fn a_growing_text_waits_for_a_mark_no_longer_than_its_sentence() {
        let read = |text: &str| -> String {
            let prose = growing(text, false);
            assert!(prose.is_sorted_by_key(|(_, at)| *at), "{prose:?}");
            prose.into_iter().map(|(c, _)| c).collect()
        };
        for (text, prose) in [
            // What may still close, in the sentence that is being written.
            ("Olá. **Texto", "Olá. "),
            ("Veja [o link](https://exam", "Veja "),
            ("Veja [[1]](https://exam.test/a_(b)?c", "Veja "),
            ("Leia [aqui][re", "Leia "),
            ("Leia [aqui]", "Leia "),
            ("Use `cargo te", "Use "),
            ("A &amp", "A "),
            ("Um <b", "Um "),
            // Half an address: what is said of it is not known yet.
            ("Veja https://github.com/ac", "Veja "),
            ("Abri src/sync/re", "Abri "),
            ("O PR está em https:", "O PR está em "),
            ("Veja https://github.com/acme/shop e", "Veja github.com e"),
            ("| Modelo | Voz |", ""),
            ("| Modelo | Voz |\n| --", ""),
            // The sentence ended: a mark closes later or never, without a sound.
            ("**Olá. Texto", "Olá. Texto"),
            ("Use `cargo test. Then", "Use cargo test. Then"),
            ("Leia [aqui. Depois", "Leia [aqui. Depois"),
            ("Um | dois. Depois", "Um | dois. Depois"),
            // The next letter settles it.
            (
                "Ele espera [src/sync.ts:42-48]. ",
                "Ele espera [src/sync.ts:42-48]. ",
            ),
            (
                "Ele espera [src/sync.ts:42]. A",
                "Ele espera [src/sync.ts:42]. A",
            ),
            ("| x | y\nDepois", "| x | y Depois"),
            ("A nota[^1] diz", "A nota diz"),
            // A link whose address comes at the end of the message.
            ("Leia [o guia][r1]. Depois", "Leia o guia. Depois"),
            ("Leia [**o** guia][]. Depois", "Leia o guia. Depois"),
            ("É m[0][1]. Depois", "É m[0][1]. Depois"),
            ("São cinco [1][2]. Depois", "São cinco [1][2]. Depois"),
            ("É [a.ts:1][b.ts:2]. Depois", "É [a.ts:1][b.ts:2]. Depois"),
            // Never the start of anything.
            (
                "2 * 3, snake_case, 5*3 = 15, a < b & c",
                "2 * 3, snake_case, 5*3 = 15, a < b & c",
            ),
            // Code that is not read holds nothing back.
            (
                "Antes.\n\n```ts\nconst a = b[0] * 2\n```\n\nDepois. E",
                "Antes. Depois. E",
            ),
        ] {
            assert_eq!(read(text), prose, "{text}");
        }
        let long = format!("Um [{} fim", "a ".repeat(UNSURE));
        assert!(read(&long).ends_with(" fim"), "{}", read(&long));
    }

    #[test]
    fn emphasis_is_read_without_asterisks_or_underscores() {
        assert_eq!(
            spoken("Use **Piper** para *ler* e __ouvir__ com _clareza_."),
            "Use Piper para ler e ouvir com clareza."
        );
        assert_eq!(
            spoken("***Muito importante***: **voz com *ênfase* dentro**."),
            "Muito importante: voz com ênfase dentro."
        );
    }

    #[test]
    fn headings_lists_quotes_and_checkboxes_keep_words_not_markers() {
        assert_eq!(
            spoken(
                "# Resumo\n\n> **Pronto.**\n\n- [x] Voz instalada\n- [ ] Fazer teste\n\n---\n\n1. Primeiro\n2. Segundo"
            ),
            "Resumo Pronto. Voz instalada Fazer teste Primeiro Segundo"
        );
        assert_eq!(
            spoken("Título\n======\n\n~~antigo~~ novo"),
            "Título antigo novo"
        );
    }

    #[test]
    fn links_keep_labels_and_do_not_read_hidden_addresses() {
        assert_eq!(
            spoken("Veja [o **manual**](https://example.test/a_(b)?secret=abc)."),
            "Veja o manual."
        );
        assert_eq!(
            spoken("Leia [aqui][ref].\n\n[ref]: https://example.test/long-url"),
            "Leia aqui."
        );
        assert_eq!(
            spoken("![Diagrama da voz](https://example.test/chart.png)"),
            "Diagrama da voz"
        );
    }

    #[test]
    fn table_cells_and_paragraphs_remain_separated() {
        assert_eq!(
            spoken("| Modelo | Idioma |\n| --- | --- |\n| **Faber** | Português |\n\nFim."),
            "Modelo Idioma Faber Português Fim."
        );
    }

    #[test]
    fn code_blocks_are_omitted_but_inline_code_is_read() {
        assert_eq!(
            spoken(
                "Execute `piper --help`.\n\n```python\nprint('**não ler**')\n```\n\nDepois teste."
            ),
            "Execute piper --help. Depois teste."
        );
        assert_eq!(
            spoken("Antes.\n\n~~~rust\nfn main() {}\n~~~\n\nDepois."),
            "Antes. Depois."
        );
        assert_eq!(spoken("Texto.\n\n```\nbloco incompleto"), "Texto.");
        assert!(prepare("```\napenas código\n```", TextFormat::Markdown, 100).is_err());
    }

    #[test]
    fn literal_symbols_are_not_blindly_deleted() {
        assert_eq!(
            spoken("2 * 3 = 6; snake_case; R$ 5,00; C++; 50%."),
            "2 * 3 = 6; snake_case; R$ 5,00; C++; 50%."
        );
        assert_eq!(
            spoken(r"Um \* literal e `**literal**`."),
            "Um * literal e **literal**."
        );
        assert_eq!(spoken("A &amp; B &lt; C."), "A & B < C.");
    }

    #[test]
    fn plain_input_preserves_rendered_selection_and_markup_literally() {
        assert_eq!(
            prepare(" **literal**\n2 * 3 ", TextFormat::Plain, 100).unwrap(),
            "**literal**\n2 * 3"
        );
    }

    #[test]
    fn limit_applies_after_markdown_conversion_and_keeps_unicode() {
        let input = "**Olá** [mundo](https://example.test/long)";
        assert_eq!(
            prepare(input, TextFormat::Markdown, 9).unwrap(),
            "Olá mundo"
        );
        assert!(prepare(input, TextFormat::Markdown, 5).is_err());
        assert!(prepare("---", TextFormat::Markdown, 100).is_err());
    }

    #[test]
    fn raw_html_is_not_spoken_or_executed() {
        assert_eq!(
            spoken("Texto <b>importante</b><br>Fim."),
            "Texto importante Fim."
        );
        assert_eq!(
            spoken("Antes.\n\n<script>alert('nunca executar')</script>\n\nDepois."),
            "Antes. Depois."
        );
    }
}
