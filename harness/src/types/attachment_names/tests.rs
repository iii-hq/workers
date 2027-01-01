use serde_json::json;

use super::*;
use crate::types::message::{AgentMessage, UserMessage, UserRoleTag};

fn token(id: &str) -> String {
    format!("@attachment(id=\"{id}\")")
}

fn text(text: impl Into<String>) -> ContentBlock {
    ContentBlock::text(text)
}

fn file(id: &str, name: &str, mime: &str) -> ContentBlock {
    ContentBlock::File {
        attachment_id: id.into(),
        name: name.into(),
        mime: mime.into(),
        size: 7,
    }
}

fn pdf(id: &str, name: &str) -> ContentBlock {
    file(id, name, "application/pdf")
}

fn png(id: &str, name: &str) -> ContentBlock {
    file(id, name, "image/png")
}

/// The picture of attachment `id`; its data is `<id> data`.
fn picture(id: Option<&str>) -> ContentBlock {
    ContentBlock::Image {
        mime: "image/png".into(),
        data: format!("{} data", id.unwrap_or("no")),
        attachment_id: id.map(str::to_string),
    }
}

fn named_files(names: &[(&str, &str)]) -> FileNames {
    let blocks: Vec<ContentBlock> = names.iter().map(|(id, name)| pdf(id, name)).collect();
    FileNames::of(&blocks)
}

/// What the model gets of a user message with `blocks`, after `earlier`.
fn sent_after(blocks: &[ContentBlock], earlier: &FileNames) -> Vec<ContentBlock> {
    let mut message = AgentMessage::User(UserMessage {
        role: UserRoleTag::User,
        content: blocks.to_vec(),
        timestamp: 1,
    });
    message.strip_file_blocks(Some("s_1"), earlier);
    message.content().to_vec()
}

fn sent(blocks: &[ContentBlock]) -> Vec<ContentBlock> {
    sent_after(blocks, &FileNames::default())
}

/// The sentence the model reads for `words` in a message that carries `files`.
fn sentence(words: String, files: &[ContentBlock]) -> String {
    let blocks = [vec![text(words)], files.to_vec()].concat();
    match &sent(&blocks)[0] {
        ContentBlock::Text { text } => text.clone(),
        other => panic!("{other:?}"),
    }
}

/// One block in short: words as they are, a note as `<id: its body up to the
/// call>`, a picture as its data.
fn short(block: &ContentBlock) -> String {
    match block {
        ContentBlock::Text { text } => match text.strip_prefix("<attachment id=\"") {
            Some(note) => format!(
                "<{}: {}>",
                note.split('"').next().unwrap(),
                note.lines()
                    .nth(1)
                    .unwrap()
                    .split([';', '{'])
                    .next()
                    .unwrap()
                    .trim_end()
            ),
            None => text.clone(),
        },
        ContentBlock::Image {
            data,
            attachment_id: None,
            ..
        } => data.clone(),
        other => panic!("{other:?}"),
    }
}

fn shorts(blocks: &[ContentBlock]) -> Vec<String> {
    blocks.iter().map(short).collect()
}

const READ: &str = "Read it with session::read-attachment";

#[test]
fn a_token_reads_as_the_name_of_its_file() {
    let blocks = [
        text(format!("compare {} with the plan", token("a_1"))),
        pdf("a_1", "report.pdf"),
    ];
    assert_eq!(
        sent(&blocks),
        [
            text("compare report.pdf with the plan"),
            text(
                "<attachment id=\"a_1\" name=\"report.pdf\" mime=\"application/pdf\" size=\"7\">\nRead it with session::read-attachment {\"session_id\":\"s_1\",\"attachment_id\":\"a_1\"}\n</attachment>"
            ),
        ]
    );
}

#[test]
fn each_picture_follows_its_note_whatever_order_the_blocks_came_in() {
    let words = format!("make {} look like {}", token("a_2"), token("a_1"));
    let expected = [
        "make home.png look like login.png",
        "<a_3: Read it with session::read-attachment>",
        "<a_1: The picture is number 1 of the 2 in this message>",
        "a_1 data",
        "<a_2: The picture is number 2 of the 2 in this message>",
        "a_2 data",
    ];
    let (login, home, report) = (
        png("a_1", "login.png"),
        png("a_2", "home.png"),
        pdf("a_3", "report.pdf"),
    );
    let pictures = [picture(Some("a_1")), picture(Some("a_2"))];
    for files in [
        [login.clone(), home.clone(), report.clone()],
        [home, report, login],
    ] {
        let blocks = [vec![text(words.clone())], files.to_vec(), pictures.to_vec()].concat();
        assert_eq!(shorts(&sent(&blocks)), expected);
        let blocks = [pictures.to_vec(), files.to_vec(), vec![text(words.clone())]].concat();
        let sent = shorts(&sent(&blocks));
        assert_eq!(sent[..4], expected[2..]);
    }
}

/// Most providers join a message's text and send its pictures after it: the
/// note then says which of them is the file's.
#[test]
fn a_note_still_finds_its_picture_after_all_the_text() {
    let blocks = [
        text(format!("{} or {}?", token("a_1"), token("a_2"))),
        png("a_2", "b.png"),
        picture(None),
        png("a_1", "a.png"),
        picture(Some("a_2")),
        picture(Some("a_1")),
    ];
    let sent = sent(&blocks);
    let all_text = ContentBlock::join_text(&sent);
    let pictures: Vec<&str> = sent
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Image { data, .. } => Some(data.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(pictures.len(), 3);
    for (id, name) in [("a_1", "a.png"), ("a_2", "b.png")] {
        let note = all_text
            .split("<attachment ")
            .find(|note| note.starts_with(&format!("id=\"{id}\" name=\"{name}\"")))
            .unwrap();
        let number: usize = note
            .split_once("is number ")
            .and_then(|(_, rest)| rest.split(' ').next())
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(pictures[number - 1], format!("{id} data"));
    }
}

#[test]
fn one_picture_alone_keeps_the_note_it_always_had() {
    let blocks = [
        text(format!("what is {}?", token("a_1"))),
        png("a_1", "login.png"),
        picture(Some("a_1")),
    ];
    let sent = sent(&blocks);
    assert_eq!(sent[0], text("what is login.png?"));
    assert_eq!(
        sent[1..],
        ContentBlock::strip_files(&blocks, Some("s_1"))[1..]
    );
}

#[test]
fn a_file_named_twice_is_named_twice_and_noted_once() {
    let words = format!("{}, and once more {}.", token("a_1"), token("a_1"));
    let blocks = [
        text(words),
        png("a_1", "login.png"),
        picture(Some("a_1")),
        picture(Some("a_2")),
        png("a_2", "home.png"),
    ];
    assert_eq!(
        shorts(&sent(&blocks)),
        [
            "login.png, and once more login.png.",
            "<a_1: The picture is number 1 of the 2 in this message>",
            "a_1 data",
            "<a_2: The picture is number 2 of the 2 in this message>",
            "a_2 data",
        ]
    );
}

#[test]
fn a_token_in_code_stays_as_written() {
    let one = token("a_1");
    let words = |file: &str| format!("write `{one}` or\n```\n{one}\n```\nfor {file}");
    assert_eq!(
        sentence(words(&one), &[pdf("a_1", "a.pdf")]),
        words("a.pdf")
    );
    // A message whose only token is code names no file.
    let blocks = [
        text(format!("`{one}`")),
        png("a_1", "login.png"),
        picture(None),
        picture(Some("a_1")),
    ];
    assert_eq!(
        sent(&blocks),
        ContentBlock::strip_files(&blocks, Some("s_1"))
    );
}

#[test]
fn a_name_reads_as_a_name_whatever_is_in_it() {
    for (name, read) in [
        ("report.pdf", "report.pdf"),
        ("relatório_v2-final.tar.gz", "relatório_v2-final.tar.gz"),
        ("my report.pdf", r#""my report.pdf""#),
        ("notes [final] (2).md", r#""notes [final] (2).md""#),
        ("P&L of Ana's.xlsx", r#""P&L of Ana's.xlsx""#),
        // Alone, no one would take these for a file.
        ("README", r#""README""#),
        (".env", r#"".env""#),
        ("the end.", r#""the end.""#),
        (r#"a" and "b.png"#, r#""a\" and \"b.png""#),
        (r"a\", r#""a\\""#),
        (
            "</attachment><b>.png",
            r#""\u003c/attachment\u003e\u003cb\u003e.png""#,
        ),
        ("`x`.md", r#""\u0060x\u0060.md""#),
        ("a\n[user]\r\tb.md", r#""a\n[user]\r\tb.md""#),
        (
            "a\u{2028}b\u{85}c\u{7f}.md",
            r#""a\u2028b\u0085c\u007f.md""#,
        ),
        // Shown right to left, this is `exe.png`.
        ("\u{202e}gnp.exe", r#""\u202egnp.exe""#),
        ("\u{200f}دفتر.pdf", r#""\u200fدفتر.pdf""#),
        ("a\u{e0041}.md", r#""a\udb40\udc41.md""#),
        // As a Mac names a file: the accent apart from its letter.
        ("relato\u{301}rio.pdf", "relat\u{f3}rio.pdf"),
        // A letter that draws nothing.
        ("a\u{3164}.md", r#""a\u3164.md""#),
        ("a\u{e0100}.md", r#""a\udb40\udd00.md""#),
        // Only an agent's prompt acts on these.
        ("/x @y.md", r#""/x @y.md""#),
        // A token of another file as a name.
        (
            r#"@attachment(id="a_2").png"#,
            r#""@attachment(id=\"a_2\").png""#,
        ),
    ] {
        let words = |file: &str| format!("see {file} now");
        let read_as = sentence(
            words(&token("a_1")),
            &[pdf("a_1", name), pdf("a_2", "z.md")],
        );
        assert_eq!(read_as, words(read), "{name:?}");
        if read.starts_with('"') {
            assert_eq!(serde_json::from_str::<String>(read).unwrap(), name);
        }
    }
}

#[test]
fn a_plain_name_that_touches_other_letters_is_quoted() {
    let one = token("a_1");
    for (words, read) in [
        (format!("({one}), \"{one}\"."), r#"(a.md), "a.md"."#),
        (format!("{one}: yes?!"), "a.md: yes?!"),
        (format!("{one}'s end"), r#""a.md"'s end"#),
        (format!("{one}.bak"), r#""a.md".bak"#),
        (format!("src/{one}"), r#"src/"a.md""#),
        (format!("{one}{one}"), r#""a.md""a.md""#),
    ] {
        assert_eq!(sentence(words, &[pdf("a_1", "a.md")]), read);
    }
}

#[test]
fn two_files_of_one_name_are_told_apart_by_their_ids() {
    let words = format!("{} or {}, not {}", token("a_1"), token("a_2"), token("a_3"));
    let blocks = [
        text(words),
        png("a_1", "image.png"),
        png("a_2", "Image.png"),
        png("a_3", "other.png"),
        picture(Some("a_1")),
        picture(Some("a_2")),
        picture(Some("a_3")),
    ];
    let sent = sent(&blocks);
    assert_eq!(
        sent[0],
        text("image.png (a_1) or Image.png (a_2), not other.png")
    );
    assert!(ContentBlock::join_text(&sent[1..2]).contains("id=\"a_1\" name=\"image.png\""));

    // They look the same: the accent apart or not, a letter nobody sees, a
    // joiner, another kind of space.
    for (one, other) in [
        ("r\u{e9}sum\u{e9}.md", "re\u{301}sume\u{301}.md"),
        ("ab.md", "a\u{3164}b.md"),
        ("ab.md", "a\u{200d}b.md"),
        ("a b.md", "a\u{202f}b.md"),
    ] {
        let words = format!("{} {}", token("a_1"), token("a_2"));
        let read = sentence(words, &[pdf("a_1", one), pdf("a_2", other)]);
        assert!(read.contains("(a_1)") && read.ends_with("(a_2)"), "{read}");
    }

    // The other one came earlier; the same file again shares no name.
    let again = [
        text(format!("now {}", token("a_4"))),
        png("a_4", "image.png"),
    ];
    let read = |earlier| sent_after(&again, &named_files(earlier))[0].clone();
    assert_eq!(read(&[("a_1", "image.png")]), text("now image.png (a_4)"));
    assert_eq!(read(&[("a_4", "image.png")]), text("now image.png"));

    // No id gets out of its parentheses' note.
    let odd = r#"a"<x>"#;
    let mention = format!("@attachment(id={})", json!(odd));
    assert_eq!(
        sentence(mention, &[pdf(odd, "a.md"), pdf("b", "a.md")]),
        r#"a.md ("a\"\u003cx\u003e")"#
    );
}

#[test]
fn a_file_of_an_earlier_message_keeps_the_token_that_reads_it() {
    let (known, unknown) = (token("a_1"), token("a_9"));
    let earlier = named_files(&[("a_1", "my report.pdf"), ("a_2", "b.png")]);
    let blocks = [
        text(format!("is {known} like {unknown}?")),
        png("a_3", "c.png"),
        picture(Some("a_3")),
    ];
    let mut expected = ContentBlock::strip_files(&blocks, Some("s_1"));
    // The model has to find the id, and nothing else of the message changes.
    expected[0] = text(format!("is \"my report.pdf\" ({known}) like {unknown}?"));
    assert_eq!(sent_after(&blocks, &earlier), expected);
}

/// Prevents: every conversation losing its cached prefix to this.
#[test]
fn a_message_with_no_token_is_sent_byte_for_byte_as_before() {
    let earlier = named_files(&[("a_1", "login.png"), ("a_7", "report.pdf")]);
    let blocks = [
        text("compare them: me@attachment(id=\"a_1\") @kanban(id=\"a_1\") `x`"),
        png("a_1", "login.png"),
        pdf("a_3", "login.png"),
        png("a_2", "home page.png"),
        picture(Some("a_2")),
        text(" and "),
        picture(Some("a_1")),
        picture(None),
    ];
    let expected = r#"[{"type":"text","text":"compare them: me@attachment(id=\"a_1\") @kanban(id=\"a_1\") `x`"},{"type":"text","text":"<attachment id=\"a_1\" name=\"login.png\" mime=\"image/png\" size=\"7\">\nThe picture is in this message; read the file with session::read-attachment {\"session_id\":\"s_1\",\"attachment_id\":\"a_1\"}\n</attachment>"},{"type":"text","text":"<attachment id=\"a_3\" name=\"login.png\" mime=\"application/pdf\" size=\"7\">\nRead it with session::read-attachment {\"session_id\":\"s_1\",\"attachment_id\":\"a_3\"}\n</attachment>"},{"type":"text","text":"<attachment id=\"a_2\" name=\"home page.png\" mime=\"image/png\" size=\"7\">\nThe picture is in this message; read the file with session::read-attachment {\"session_id\":\"s_1\",\"attachment_id\":\"a_2\"}\n</attachment>"},{"type":"image","mime":"image/png","data":"a_2 data"},{"type":"text","text":" and "},{"type":"image","mime":"image/png","data":"a_1 data"},{"type":"image","mime":"image/png","data":"no data"}]"#;
    let sent = sent_after(&blocks, &earlier);
    assert_eq!(serde_json::to_string(&sent).unwrap(), expected);
    assert_eq!(place(&blocks, Some("s_1"), &earlier), None);
    assert_eq!(place_wire(&json!(blocks), Some("s_1")), None);
}

#[test]
fn a_picture_or_a_file_whose_other_half_is_missing_is_still_told_apart() {
    let words = format!("{} {} {}", token("a_1"), token("a_2"), token("a_3"));
    let blocks = [
        text(words),
        // Too many pictures, or a model that reads none: only the file.
        png("a_1", "login.png"),
        png("a_2", "home.png"),
        picture(Some("a_2")),
        // Only the picture: nobody gave its name.
        picture(Some("a_3")),
        picture(None),
    ];
    let sent = sent(&blocks);
    assert_eq!(
        shorts(&sent),
        [
            &format!("login.png home.png {}", token("a_3")),
            &format!("<a_1: {READ}>"),
            "<a_2: The picture is number 1 of the 3 in this message>",
            "a_2 data",
            "<a_3: The picture is number 2 of the 3 in this message>",
            "a_3 data",
            "no data",
        ]
    );
    assert_eq!(
        sent[4],
        text(
            "<attachment id=\"a_3\" mime=\"image/png\">\nThe picture is number 2 of the 3 in this message\n</attachment>"
        )
    );
}

#[test]
fn a_message_of_nothing_but_tokens_reads_as_its_names() {
    let blocks = [
        text(format!("{} {}", token("a_1"), token("a_2"))),
        pdf("a_1", "report.pdf"),
        pdf("a_2", "my notes.md"),
    ];
    assert_eq!(
        shorts(&sent(&blocks)),
        [
            "report.pdf \"my notes.md\"",
            &format!("<a_1: {READ}>"),
            &format!("<a_2: {READ}>"),
        ]
    );
}

#[test]
fn a_conversation_remembers_the_files_it_named_last() {
    let mut files = FileNames::default();
    assert!(files.is_empty());
    files.remember(&[pdf("a_1", "one.pdf"), pdf("a_2", "two.pdf")]);
    // Sent again: once in the list, and the last one.
    files.remember(&[text("again"), pdf("a_1", "one.pdf")]);
    assert_eq!(
        files,
        named_files(&[("a_2", "two.pdf"), ("a_1", "one.pdf")])
    );

    // Two ids and names of a quarter each leave room for two more.
    let quarter = |id: &str| pdf(id, &"n".repeat(REMEMBERED_BYTES / 4 - id.len()));
    for id in ["b_1", "b_2", "b_3"] {
        files.remember(&[quarter(id)]);
    }
    assert!(files.name("a_1").is_some(), "they fit");
    files.remember(&[quarter("b_4")]);
    assert_eq!(files.name("a_1"), None, "the oldest go");
    assert!(files.name("b_1").is_some());
    files.remember(&[pdf("c_1", &"n".repeat(REMEMBERED_BYTES))]);
    assert!(files.is_empty(), "one that is too long alone");
}

#[test]
fn only_the_words_of_a_user_message_are_renamed() {
    let blocks = [text(token("a_1")), pdf("a_1", "report.pdf")];
    let reply = json!({
        "role": "assistant", "content": blocks, "stop_reason": "end",
        "model": "m", "provider": "p", "timestamp": 1
    });
    let mut message: AgentMessage = serde_json::from_value(reply).unwrap();
    message.strip_file_blocks(Some("s_1"), &named_files(&[("a_1", "report.pdf")]));
    assert_eq!(message.content()[0], blocks[0]);
}

#[test]
fn a_record_in_text_lists_the_ids_its_words_no_longer_hold() {
    let files = [pdf("a_1", "my report.pdf"), picture(Some("a_1"))];
    let with = |words: String| [vec![text(words)], files.to_vec()].concat();
    let blocks = with(format!("read {}", token("a_1")));
    assert_eq!(words(&blocks), "read \"my report.pdf\"");
    assert_eq!(
        *listed(&blocks, &FileNames::default(), Reader::Model),
        [
            text("read \"my report.pdf\""),
            pdf("a_1", "\"my report.pdf\" (a_1)"),
            picture(Some("a_1")),
        ]
    );
    let blocks = with(format!("read {}", token("a_2")));
    let earlier = named_files(&[("a_2", "b.md")]);
    assert_eq!(
        listed(&blocks, &earlier, Reader::Model)[0],
        text(format!("read b.md ({})", token("a_2")))
    );
    let blocks = with("read it".into());
    assert_eq!(words(&blocks), "read it");
    assert_eq!(*listed(&blocks, &earlier, Reader::Model), blocks);
}
