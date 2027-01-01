//! Plain text out of Markdown, for a caller that asked for `text`. The same Markdown always gives the same text, so
//! offsets into it hold from window to window.
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

pub fn plain(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    // The number of the next item of each open list; `None` for one with bullets.
    let mut lists: Vec<Option<u64>> = Vec::new();
    for event in Parser::new_ext(markdown, Options::ENABLE_TABLES) {
        match event {
            // `<br>` is how a table cell breaks its line.
            Event::InlineHtml(tag) if tag.starts_with("<br") => out.push(' '),
            Event::Text(text) | Event::Code(text) | Event::Html(text) | Event::InlineHtml(text) => {
                out.push_str(&text);
            }
            Event::SoftBreak | Event::HardBreak => out.push('\n'),
            Event::Start(Tag::List(first)) => {
                if !lists.is_empty() {
                    end_line(&mut out, 1);
                }
                lists.push(first);
            }
            Event::Start(Tag::Item) => {
                out.push_str(&"  ".repeat(lists.len().saturating_sub(1)));
                match lists.last_mut() {
                    Some(Some(number)) => {
                        out.push_str(&format!("{number}. "));
                        *number = number.saturating_add(1);
                    }
                    _ => out.push_str("- "),
                }
            }
            Event::End(TagEnd::TableCell) => out.push('\t'),
            Event::End(TagEnd::Item | TagEnd::TableHead | TagEnd::TableRow) => {
                end_line(&mut out, 1);
            }
            Event::End(TagEnd::List(_)) => {
                lists.pop();
                end_line(&mut out, if lists.is_empty() { 2 } else { 1 });
            }
            Event::End(
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::CodeBlock
                | TagEnd::HtmlBlock
                | TagEnd::BlockQuote(_)
                | TagEnd::Table,
            )
            | Event::Rule => end_line(&mut out, 2),
            _ => {}
        }
    }
    out.truncate(out.trim_end().len());
    out
}

/// Ends the line, with `breaks` line breaks in place of whatever space there is.
fn end_line(out: &mut String, breaks: usize) {
    out.truncate(out.trim_end().len());
    if !out.is_empty() {
        out.push_str(&"\n".repeat(breaks));
    }
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn r15_text_has_the_words_without_the_marks() {
        assert_eq!(
            plain(
                "# Report\n\nThe **total** is [here](https://example.org/x) in `a_b`.\nNext line.\n\n---\n\nEnd"
            ),
            "Report\n\nThe total is here in a_b.\nNext line.\n\nEnd"
        );
        assert_eq!(plain("5 \\* 3 \\_ x"), "5 * 3 _ x");
        assert_eq!(plain(""), "");
    }

    #[test]
    fn r15_lists_and_tables_keep_their_lines() {
        assert_eq!(
            plain("- one\n- two\n  1. deep\n  2. deeper\n- three\n\nAfter"),
            "- one\n- two\n  1. deep\n  2. deeper\n- three\n\nAfter"
        );
        assert_eq!(
            plain("| Name | Sum |\n|---|---|\n| A<br>B | 1 |\n| C | 2 |\n\nAfter"),
            "Name\tSum\nA B\t1\nC\t2\n\nAfter"
        );
    }

    #[test]
    fn r7_the_same_markdown_gives_the_same_text() {
        let markdown = "# A\n\n- b\n- c\n\n```\ncode\n```\n";
        assert_eq!(plain(markdown), plain(markdown));
        assert_eq!(plain(markdown), "A\n\n- b\n- c\n\ncode");
    }
}
