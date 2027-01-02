//! Markdown, as Atlassian's document format.
//!
//! What that format can't show is refused by its name and never dropped in silence. `[@Ana](accountid:5b1…)` mentions a
//! person; a plain `@Ana` is text and mails nobody.
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use serde_json::{Value, json};

use crate::error::{Failure, Res, codes};
use crate::text::clean;

/// Jira's own limit for one text is 32,767 characters.
pub(super) const MOST: usize = 32_000;
const MENTION: &str = "accountid:";

/// A document for a description or a comment.
pub fn to_adf(markdown: &str) -> Res<Value> {
    let markdown = clean(markdown);
    if markdown.chars().count() > MOST {
        return Err(refused(&format!("a text of more than {MOST} characters")));
    }
    let mut build = Build {
        open: vec![Node::new("doc")],
        marks: Vec::new(),
    };
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    for event in Parser::new_ext(&markdown, options) {
        build.take(event)?;
    }
    let mut document = build.open.remove(0).finished();
    document["version"] = json!(1);
    Ok(document)
}

fn refused(what: &str) -> Failure {
    Failure::new(
        codes::INVALID_REQUEST,
        format!("Jira's text can't hold {what}"),
    )
}

struct Node {
    kind: &'static str,
    attrs: Value,
    content: Vec<Value>,
}

impl Node {
    fn new(kind: &'static str) -> Self {
        Self::with(kind, Value::Null)
    }

    fn with(kind: &'static str, attrs: Value) -> Self {
        Self {
            kind,
            attrs,
            content: Vec::new(),
        }
    }

    fn finished(mut self) -> Value {
        // These may not be empty.
        if matches!(
            self.kind,
            "listItem" | "tableCell" | "tableHeader" | "blockquote"
        ) && self.content.is_empty()
        {
            self.content
                .push(json!({ "type": "paragraph", "content": [] }));
        }
        let mut node = json!({ "type": self.kind });
        // A row of a table only remembers that it is the head.
        if self.attrs.is_object() {
            node["attrs"] = self.attrs;
        }
        if self.kind != "rule" {
            node["content"] = Value::Array(self.content);
        }
        node
    }

    /// Holds blocks and no text of its own.
    fn holds_blocks(&self) -> bool {
        matches!(
            self.kind,
            "doc" | "listItem" | "tableCell" | "tableHeader" | "blockquote"
        )
    }
}

struct Build {
    /// The outermost first.
    open: Vec<Node>,
    marks: Vec<Value>,
}

impl Build {
    fn top(&mut self) -> &mut Node {
        self.open.last_mut().expect("the document stays open")
    }

    fn take(&mut self, event: Event<'_>) -> Res<()> {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => {
                self.end(tag);
                Ok(())
            }
            Event::Text(text) => {
                self.text(&text, self.marks.clone());
                Ok(())
            }
            Event::Code(text) => {
                // Code can be a link, and nothing else besides. Its words stay the same.
                let mut marks = self.marks.clone();
                marks.retain(|mark| mark["type"] == "link");
                marks.push(json!({ "type": "code" }));
                self.text(&text, marks);
                Ok(())
            }
            Event::SoftBreak => {
                self.text(" ", self.marks.clone());
                Ok(())
            }
            Event::HardBreak => {
                self.inline(json!({ "type": "hardBreak" }));
                Ok(())
            }
            Event::Rule => self
                .open(Node::new("rule"), "a line across")
                .map(|()| self.close()),
            Event::Html(_) | Event::InlineHtml(_) => Err(refused(
                "HTML. For a sign such as < write \\<, or put the text into `code`",
            )),
            _ => Err(refused("this kind of Markdown")),
        }
    }

    fn start(&mut self, tag: Tag<'_>) -> Res<()> {
        match tag {
            Tag::Paragraph => self.open(Node::new("paragraph"), "a paragraph"),
            Tag::Heading { level, .. } => self.open(
                Node::with("heading", json!({ "level": level as u8 })),
                "a heading",
            ),
            Tag::BlockQuote(_) => self.open(Node::new("blockquote"), "a quote"),
            Tag::CodeBlock(kind) => {
                let language = match &kind {
                    CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or(""),
                    CodeBlockKind::Indented => "",
                };
                let attrs = match language {
                    "" => Value::Null,
                    language => json!({ "language": language }),
                };
                self.open(Node::with("codeBlock", attrs), "a block of code")
            }
            Tag::List(None) => self.open(Node::new("bulletList"), "a list"),
            Tag::List(Some(first)) => self.open(
                Node::with("orderedList", json!({ "order": first })),
                "a list",
            ),
            Tag::Item => self.open(Node::new("listItem"), "a list"),
            Tag::Table(_) => self.open(Node::new("table"), "a table"),
            Tag::TableHead => self.open(Node::with("tableRow", json!("head")), "a table"),
            Tag::TableRow => self.open(Node::new("tableRow"), "a table"),
            Tag::TableCell => {
                let is_head = self.top().attrs == "head";
                let kind = if is_head { "tableHeader" } else { "tableCell" };
                self.open(Node::new(kind), "a table")
            }
            Tag::Emphasis => self.mark(json!({ "type": "em" })),
            Tag::Strong => self.mark(json!({ "type": "strong" })),
            Tag::Strikethrough => self.mark(json!({ "type": "strike" })),
            Tag::Link { dest_url, .. } => self.link(&dest_url),
            Tag::Image { .. } => Err(refused(
                "a picture here: attach it in Jira, or write its address",
            )),
            Tag::HtmlBlock => Err(refused(
                "HTML. For a sign such as < write \\<, or put the text into `code`",
            )),
            _ => Err(refused("this kind of Markdown")),
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                self.marks.pop();
            }
            TagEnd::Link => match self.top().kind {
                "mention" => {
                    let mention = self.open.pop().expect("just looked at");
                    let name: String = mention
                        .content
                        .iter()
                        .filter_map(|text| text["text"].as_str())
                        .collect();
                    let text = format!("@{}", name.trim_start_matches('@'));
                    let id = mention.attrs;
                    self.inline(json!({ "type": "mention", "attrs": { "id": id, "text": text } }));
                }
                _ => {
                    self.marks.pop();
                }
            },
            TagEnd::CodeBlock => {
                // The last line break belongs to the fence.
                if let Some(last) = self.top().content.last_mut() {
                    let text = last["text"].as_str().unwrap_or_default();
                    let text = text.strip_suffix('\n').unwrap_or(text).to_owned();
                    last["text"] = json!(text);
                }
                let empty = |node: &Value| node["text"] == "";
                self.top().content.retain(|node| !empty(node));
                self.close();
            }
            _ => self.close(),
        }
    }

    fn mark(&mut self, mark: Value) -> Res<()> {
        self.marks.push(mark);
        Ok(())
    }

    fn link(&mut self, address: &str) -> Res<()> {
        if let Some(id) = address.strip_prefix(MENTION) {
            let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_');
            if id.is_empty() || id.len() > 128 || !id.chars().all(plain) {
                return Err(Failure::new(
                    codes::INVALID_REQUEST,
                    "a mention is [@Name](accountid:<id>), with the id from atlassian::jira::users::find",
                ));
            }
            self.open.push(Node::with("mention", json!(id)));
            return Ok(());
        }
        let lower = address.to_ascii_lowercase();
        if !["http://", "https://", "mailto:"]
            .iter()
            .any(|start| lower.starts_with(start))
        {
            return Err(refused("a link that isn't a whole address, with https://"));
        }
        self.mark(json!({ "type": "link", "attrs": { "href": address } }))
    }

    /// Opens a block, where Jira takes one of its kind.
    fn open(&mut self, node: Node, what: &str) -> Res<()> {
        let inside = self.top().kind;
        let fits = match inside {
            "listItem" => matches!(
                node.kind,
                "paragraph" | "bulletList" | "orderedList" | "codeBlock"
            ),
            "blockquote" => matches!(
                node.kind,
                "paragraph" | "bulletList" | "orderedList" | "codeBlock"
            ),
            _ => true,
        };
        if !fits {
            let place = if inside == "listItem" {
                "a list"
            } else {
                "a quote"
            };
            return Err(refused(&format!("{what} inside {place}")));
        }
        self.open.push(node);
        Ok(())
    }

    fn close(&mut self) {
        let done = self.open.pop().expect("what was opened").finished();
        self.top().content.push(done);
    }

    fn text(&mut self, text: &str, marks: Vec<Value>) {
        if text.is_empty() {
            return;
        }
        let is_code = self.top().kind == "codeBlock";
        let mut node = json!({ "type": "text", "text": text });
        if !marks.is_empty() && !is_code {
            node["marks"] = Value::Array(marks);
        }
        self.inline(node);
    }

    fn inline(&mut self, node: Value) {
        let top = self.top();
        if !top.holds_blocks() {
            join(&mut top.content, node);
            return;
        }
        // The text of a tight list and of a table comes without a paragraph around it.
        if top
            .content
            .last()
            .is_none_or(|last| last["type"] != "paragraph")
        {
            top.content
                .push(json!({ "type": "paragraph", "content": [] }));
        }
        let paragraph = top.content.last_mut().expect("just made sure of");
        if let Some(content) = paragraph["content"].as_array_mut() {
            join(content, node);
        }
    }
}

/// Puts `node` at the end, together with the text before it when both look the same.
fn join(content: &mut Vec<Value>, node: Value) {
    if let Some(last) = content.last_mut()
        && last["type"] == "text"
        && node["type"] == "text"
        && last["marks"] == node["marks"]
    {
        let both = format!(
            "{}{}",
            last["text"].as_str().unwrap_or_default(),
            node["text"].as_str().unwrap_or_default()
        );
        last["text"] = json!(both);
        return;
    }
    content.push(node);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jira::adf::to_markdown;

    fn content(markdown: &str) -> Value {
        let document = to_adf(markdown).unwrap();
        assert_eq!(
            (&document["type"], &document["version"]),
            (&json!("doc"), &json!(1))
        );
        document["content"].clone()
    }

    fn text(text: &str) -> Value {
        json!({ "type": "text", "text": text })
    }

    #[test]
    fn a18_markdown_becomes_jiras_format() {
        assert_eq!(
            content("Press **Save**\ntwice, `a*b`."),
            json!([{ "type": "paragraph", "content": [
                text("Press "),
                { "type": "text", "text": "Save", "marks": [{ "type": "strong" }] },
                text(" twice, "),
                { "type": "text", "text": "a*b", "marks": [{ "type": "code" }] },
                text("."),
            ] }])
        );
        assert_eq!(
            content("- one\n  1. in it\n- two"),
            json!([{ "type": "bulletList", "content": [
                { "type": "listItem", "content": [
                    { "type": "paragraph", "content": [text("one")] },
                    { "type": "orderedList", "attrs": { "order": 1 }, "content": [
                        { "type": "listItem", "content": [{ "type": "paragraph", "content": [text("in it")] }] },
                    ] },
                ] },
                { "type": "listItem", "content": [{ "type": "paragraph", "content": [text("two")] }] },
            ] }])
        );
        assert_eq!(
            content("| a | b |\n| --- | --- |\n| 1 | |"),
            json!([{ "type": "table", "content": [
                { "type": "tableRow", "content": [
                    { "type": "tableHeader", "content": [{ "type": "paragraph", "content": [text("a")] }] },
                    { "type": "tableHeader", "content": [{ "type": "paragraph", "content": [text("b")] }] },
                ] },
                { "type": "tableRow", "content": [
                    { "type": "tableCell", "content": [{ "type": "paragraph", "content": [text("1")] }] },
                    { "type": "tableCell", "content": [{ "type": "paragraph", "content": [] }] },
                ] },
            ] }])
        );
        assert_eq!(
            content("```rust\nlet a = 1;\n```\n\n---"),
            json!([
                { "type": "codeBlock", "attrs": { "language": "rust" }, "content": [text("let a = 1;")] },
                { "type": "rule" },
            ])
        );
        assert_eq!(content(""), json!([]));
    }

    #[test]
    fn a19_a_mention_needs_an_id() {
        assert_eq!(
            content("[@Ana Lima](accountid:557058:5b1-x) and @Ben"),
            json!([{ "type": "paragraph", "content": [
                { "type": "mention", "attrs": { "id": "557058:5b1-x", "text": "@Ana Lima" } },
                text(" and @Ben"),
            ] }])
        );
        assert!(to_adf("[@Ana](accountid:)").is_err());
        assert!(to_adf("[@Ana](<accountid:a b>)").is_err());
    }

    #[test]
    fn a18_what_jira_cannot_show_is_refused_by_name() {
        for (markdown, what) in [
            ("![x](https://example.org/x.png)", "a picture"),
            ("a <b>word</b>", "HTML"),
            ("<div>x</div>", "HTML"),
            ("a Vec<String>", "HTML"),
            ("[x](javascript:alert)", "a link that isn't a whole address"),
            ("[x](/browse/WEB-1)", "a link that isn't a whole address"),
            ("- # x", "a heading inside a list"),
            ("> > x", "a quote inside a quote"),
            (&"x".repeat(32_001), "more than 32000"),
        ] {
            let failure = to_adf(markdown).unwrap_err();
            assert!(failure.message.contains(what), "{markdown}: {failure}");
        }
        assert_eq!(
            content("a \\<b\\> 1 < 2"),
            json!([{ "type": "paragraph", "content": [text("a <b> 1 < 2")] }])
        );
    }

    #[test]
    fn what_was_read_can_be_written_back() {
        for markdown in [
            "## Steps\n\nPress **Save** *now*\\\ntwice ~~or not~~.",
            "- one\n  1. in it\n- two\n\n  3. in it",
            "> quoted\n>\n> twice",
            "````rust\nlet a = \"```\";\n````",
            "| a\\|b | c |\n| --- | --- |\n| x | y |",
            "[the page](<https://example.org/a_b>) 2 \\* 3 \\[x\\] \\<b\\> a\\_b",
            "\\# no heading\n\n12\\. no list",
        ] {
            assert_eq!(to_markdown(&to_adf(markdown).unwrap()), markdown);
        }
    }
}
