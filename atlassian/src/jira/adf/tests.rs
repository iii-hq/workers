use super::*;

fn doc(content: Value) -> String {
    to_markdown(&json!({ "type": "doc", "version": 1, "content": content }))
}

fn text(text: &str) -> Value {
    json!({ "type": "text", "text": text })
}

fn marked(words: &str, marks: Value) -> Value {
    json!({ "type": "text", "text": words, "marks": marks })
}

fn code(words: &str) -> Value {
    marked(words, json!([{ "type": "code" }]))
}

fn link(words: &str, address: &str) -> Value {
    marked(
        words,
        json!([{ "type": "link", "attrs": { "href": address } }]),
    )
}

fn paragraph(content: Value) -> Value {
    json!({ "type": "paragraph", "content": content })
}

fn item(content: Value) -> Value {
    json!({ "type": "listItem", "content": content })
}

fn table(rows: Value) -> Value {
    json!({ "type": "table", "content": rows })
}

fn row(cells: Vec<Value>) -> Value {
    json!({ "type": "tableRow", "content": cells })
}

fn cell(content: Value) -> Value {
    json!({ "type": "tableCell", "content": content })
}

#[test]
fn a14_the_usual_things_come_out_as_markdown() {
    let bold = json!([{ "type": "strong" }]);
    let numbered = |order: u64| json!({ "type": "orderedList", "attrs": { "order": order }, "content": [item(json!([paragraph(json!([text("in it")]))]))] });
    assert_eq!(
        doc(json!([
            { "type": "heading", "attrs": { "level": 2 }, "content": [text("Steps")] },
            paragraph(json!([text("Press "), marked("Save ", bold), code("a`b"), { "type": "hardBreak" }, text("twice.")])),
            { "type": "bulletList", "content": [
                item(json!([paragraph(json!([text("one")])), numbered(1)])),
                item(json!([paragraph(json!([text("two")])), numbered(3)])),
            ] },
            { "type": "taskList", "content": [
                { "type": "taskItem", "attrs": { "state": "DONE" }, "content": [text("done")] },
                { "type": "taskItem", "attrs": { "state": "TODO" }, "content": [text("open")] },
            ] },
            { "type": "codeBlock", "attrs": { "language": "rust" }, "content": [text("let a = \"```\";\n")] },
            { "type": "panel", "attrs": { "panelType": "warning" }, "content": [paragraph(json!([text("Careful")]))] },
            { "type": "rule" },
        ])),
        "## Steps\n\nPress **Save** ``a`b``\\\ntwice.\n\n- one\n  1. in it\n- two\n\n  3. in it\n\n- [x] done\n- [ ] open\n\n````rust\nlet a = \"```\";\n````\n\n> **warning:**\n>\n> Careful\n\n---"
    );
}

#[test]
fn a14_tables_people_dates_and_links() {
    let wide = json!({ "type": "tableCell", "attrs": { "colspan": 2 }, "content": [paragraph(json!([text("x")])), paragraph(json!([text("y")]))] });
    let head = |words: &str| cell(json!([paragraph(json!([text(words)]))]));
    assert_eq!(
        doc(json!([table(json!([
            row(vec![head("a|b"), head("c")]),
            row(vec![wide])
        ]))])),
        "| a\\|b | c |\n| --- | --- |\n| x / y |  |"
    );
    assert_eq!(
        doc(json!([paragraph(json!([
            { "type": "mention", "attrs": { "id": "5b1", "text": "@Ana Lima" } },
            text(" "),
            { "type": "date", "attrs": { "timestamp": "1798761600000" } },
            text(" "),
            { "type": "status", "attrs": { "text": "LATE" } },
            text(" "),
            link("the page", "https://example.org/a b?x=1&y=2&lt;"),
            text(" "),
            { "type": "inlineCard", "attrs": { "url": "https://example.org/x_y" } },
        ]))])),
        "@Ana Lima 2027-01-01 \\[LATE\\] [the page](<https://example.org/a%20b?x=1&y=2&amp;lt;>) [https://example.org/x\\_y](<https://example.org/x_y>)"
    );
    assert_eq!(date("0"), "1970-01-01");
    assert_eq!(date("951782400000"), "2000-02-29");
    assert_eq!(date("-86400000"), "1969-12-31");
    assert_eq!(date("9223372036854775807"), "(a date)");
}

#[test]
fn a17_typed_signs_stay_signs() {
    for (typed, out) in [
        ("# no heading", "\\# no heading"),
        ("  - no list", "\\- no list"),
        ("12. no list", "12\\. no list"),
        ("2 * 3 * 4", "2 \\* 3 \\* 4"),
        ("a_b", "a\\_b"),
        ("&lt;b&gt;", "\\&lt;b\\&gt;"),
        ("![x](u)", "\\!\\[x\\](u)"),
        (":--|--", "\\:--|--"),
    ] {
        assert_eq!(doc(json!([paragraph(json!([text(typed)]))])), out);
        assert_eq!(to_markdown(&json!(typed)), out);
    }
    assert_eq!(to_markdown(&json!("one\n\n    two")), "one\n\ntwo");
    let script = link("click", "javascript:alert(1)");
    assert_eq!(doc(json!([paragraph(json!([script]))])), "click");
}

/// What the security thread got a picture out of, on 29 December 2026.
#[test]
fn a17b_the_ways_a_picture_came_out_before() {
    let one = |content: Value| doc(json!([paragraph(content)]));
    let picture = "![x](u)";
    // A `!` in front of a link or a card.
    assert_eq!(
        one(json!([text("!"), link("x", "https://a.example")])),
        "\\![x](<https://a.example>)"
    );
    let card = json!({ "type": "inlineCard", "attrs": { "url": "https://a.example" } });
    assert_eq!(
        one(json!([text("!"), card])),
        "\\![https://a.example](<https://a.example>)"
    );
    // Two code spans side by side.
    assert_eq!(
        one(json!([code("a"), code(&format!("b``{picture}"))])),
        format!("`a` ```b``{picture}```")
    );
    // Empty code, also of characters nobody sees, and as a picture's address.
    assert_eq!(
        one(json!([code("\u{200B}"), text(" "), code(picture)])),
        format!("`{picture}`")
    );
    let hidden = json!({ "type": "mediaInline", "attrs": { "type": "external", "url": "\u{200B}", "alt": "p" } });
    assert_eq!(one(json!([hidden])), "(picture: p)");
    // Code in a cell.
    let cells = row(vec![
        cell(json!([paragraph(json!([code(&format!("a\\|{picture}"))]))])),
        cell(json!([{ "type": "codeBlock", "content": [text(&format!("`|{picture}"))] }])),
    ]);
    assert_eq!(
        doc(json!([table(json!([cells]))])),
        "| a\\\\\\|\\!\\[x\\](u) | \\`\\|\\!\\[x\\](u) |\n| --- | --- |"
    );
    // A backtick in an address pairs with the next code.
    assert_eq!(
        one(json!([
            link("x", "https://a.example/`"),
            text(" "),
            code(picture)
        ])),
        format!("[x](<https://a.example/%60>) `{picture}`")
    );
}

#[test]
fn a15_every_part_is_whole_by_itself() {
    let lines: String = (0..40).map(|at| format!("line {at}\n")).collect();
    let code = json!({ "type": "doc", "content": [{ "type": "codeBlock", "attrs": { "language": "sh" }, "content": [text(&lines)] }] });
    let all = parts(&code, 100);
    assert!(all.len() >= 4, "{all:?}");
    for part in &all {
        assert!(
            part.starts_with("```sh\nline ") && part.ends_with("\n```"),
            "{part}"
        );
        assert!(part.chars().count() <= 100, "{part}");
    }
    let items: Vec<Value> = (0..30)
        .map(|at| item(json!([paragraph(json!([text(&format!("item {at}"))]))])))
        .collect();
    let list = json!({ "type": "doc", "content": [{ "type": "orderedList", "attrs": { "order": 5 }, "content": items }] });
    let all = parts(&list, 80);
    assert!(
        all[0].starts_with("5. item 0\n") && all.last().unwrap().ends_with("34. item 29"),
        "{all:?}"
    );
    assert_eq!(parts(&json!(null), 10), [""; 0]);
    let short = json!("one\ntwo");
    assert_eq!(parts(&short, 100), ["one\n\ntwo"]);
    assert_eq!(parts(&short, 5), ["one", "two"]);
}

#[test]
fn a14_what_is_not_known_keeps_its_words() {
    assert_eq!(
        doc(json!([
            { "type": "somethingNew", "content": [paragraph(json!([text("inside")]))] },
            { "type": "newer", "attrs": { "text": "beside" } },
            paragraph(json!([{ "type": "newInline", "attrs": { "text": "here" } }])),
        ])),
        "inside\n\nbeside\n\nhere"
    );
    for nothing in [
        json!(null),
        json!({}),
        json!([]),
        json!({ "content": "x" }),
        json!(7),
    ] {
        assert_eq!(to_markdown(&nothing), "", "{nothing}");
    }
}

#[test]
fn a_document_as_deep_and_as_wide_as_it_likes_is_read() {
    let mut deep = paragraph(json!([text("bottom")]));
    for _ in 0..100 {
        deep = json!({ "type": "blockquote", "content": [deep] });
    }
    assert!(doc(json!([deep])).ends_with("bottom"));
    let mut cells: Vec<Value> = (0..150)
        .map(|at| cell(json!([paragraph(json!([text(&format!("c{at}"))]))])))
        .collect();
    cells[0]["attrs"] = json!({ "colspan": u64::MAX });
    let all = doc(json!([table(json!([row(cells)]))]));
    assert_eq!(
        all.lines().next().unwrap().matches(" | ").count(),
        MOST_COLUMNS - 1
    );
    assert!(all.contains("/ c149 |"), "{all}");
}

#[test]
fn what_would_be_lost_is_named() {
    let of = |content: Value| {
        not_in_markdown(&json!({ "type": "doc", "version": 1, "content": content }))
            .into_iter()
            .collect::<Vec<_>>()
    };
    let colour = marked(
        "x",
        json!([{ "type": "textColor", "attrs": { "color": "#f00" } }]),
    );
    let bold = marked(
        "x",
        json!([{ "type": "strong" }, { "type": "link", "attrs": { "href": "https://a.example" } }]),
    );
    let simple = cell(json!([paragraph(json!([text("x")]))]));
    for (content, lost) in [
        (
            json!([
                paragraph(
                    json!([bold, code("y"), { "type": "hardBreak" }, { "type": "emoji", "attrs": { "text": "😀" } }])
                ),
                table(json!([row(vec![simple.clone()])]))
            ]),
            vec![],
        ),
        (
            json!([{ "type": "mediaSingle", "content": [{ "type": "media" }] }, paragraph(json!([{ "type": "mention" }]))]),
            vec!["mentions", "pictures and files"],
        ),
        (
            json!([{ "type": "panel", "content": [paragraph(json!([colour]))] }]),
            vec!["colours, underlines or special links", "panels"],
        ),
        (
            json!([table(json!([row(vec![cell(json!([paragraph(json!(
                [code("x")]
            ))]))])]))]),
            vec!["tables with merged cells, or with more than words in one"],
        ),
        (
            json!([{ "type": "bodiedExtension", "content": [] }]),
            vec!["other parts only Jira knows"],
        ),
        (
            json!([paragraph(
                json!([{ "type": "emoji", "attrs": { "text": ":logo:" } }])
            )]),
            vec!["emoji of the site"],
        ),
    ] {
        assert_eq!(of(content.clone()), lost, "{content}");
    }
    assert!(not_in_markdown(&json!(null)).is_empty() && not_in_markdown(&json!("text")).is_empty());
}
