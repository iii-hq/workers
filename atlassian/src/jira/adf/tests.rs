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
        "@Ana Lima 2027-01-01 \\[LATE\\] [the page](<https://example.org/a%20b?x=1&y=2&amp;lt;>) [https\\://example.org/x\\_y](<https://example.org/x_y>)"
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
        "\\![https\\://a.example](<https://a.example>)"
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
    let mut header = simple.clone();
    header["type"] = json!("tableHeader");
    let headers = "tables with their headers elsewhere than in the whole first row";
    for (content, lost) in [
        (
            json!([table(json!([
                row(vec![header.clone(), header.clone()]),
                row(vec![header.clone(), simple.clone()])
            ]))]),
            vec![headers],
        ),
        (
            json!([table(json!([row(vec![simple.clone()])]))]),
            vec![headers],
        ),
        (
            json!([
                paragraph(
                    json!([bold, code("y"), { "type": "hardBreak" }, { "type": "emoji", "attrs": { "text": "😀" } }])
                ),
                table(json!([
                    row(vec![header.clone(), header.clone()]),
                    row(vec![simple.clone(), simple.clone()])
                ]))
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
            json!([table(json!([
                row(vec![header]),
                row(vec![cell(json!([paragraph(json!([code("x")]))]))])
            ]))]),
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

/// `inside` in `depth` fold-outs with the longest titles that are shown.
fn in_titles(depth: usize, inside: Vec<Value>) -> Value {
    let mut nested = json!({ "type": "expand", "attrs": { "title": "t".repeat(MOST_LABEL) }, "content": inside });
    for _ in 1..depth {
        nested = json!({ "type": "expand", "attrs": { "title": "t".repeat(MOST_LABEL) }, "content": [nested] });
    }
    json!({ "type": "doc", "content": [nested] })
}

/// What the security thread worked out on 29 December 2026: 30,000 characters in 60 titled fold-outs came to 30,000 parts
/// with all the titles in each.
#[test]
fn what_stands_around_a_text_is_not_repeated_without_end() {
    let quoted = |depth: usize| {
        let mut nested = json!(vec![paragraph(json!([text("a")])); 30_000]);
        for _ in 0..depth {
            nested = json!([{ "type": "blockquote", "content": nested }]);
        }
        json!({ "type": "doc", "content": nested })
    };
    let wide = json!({ "type": "tableCell", "attrs": { "colspan": 50 } });
    let tables = json!({ "type": "doc", "content": [table(json!(vec![row(vec![wide.clone(), wide]); 20_000]))] });
    let long = |sign: &str| paragraph(json!([text(&sign.repeat(30_000))]));
    for (name, document) in [
        ("one text in titles", in_titles(60, vec![long("a ")])),
        (
            "one text of signs in titles",
            in_titles(60, vec![long("!")]),
        ),
        (
            "many texts in titles",
            in_titles(60, vec![paragraph(json!([text("a")])); 30_000]),
        ),
        ("many texts in quotes", quoted(55)),
        ("wide rows", tables),
        (
            "a megabyte of backticks",
            json!({ "type": "doc", "content": [{ "type": "codeBlock", "content": [text(&"`\n".repeat(500_000))] }] }),
        ),
        (
            "many small texts",
            json!({ "type": "doc", "content": vec![paragraph(json!([text("a")])); 100_000] }),
        ),
    ] {
        let given = document.to_string().len();
        let began = std::time::Instant::now();
        let (small, large, whole) = (
            parts(&document, 8_000),
            parts(&document, 20_000),
            to_markdown(&document),
        );
        let took = began.elapsed();
        for (all, most) in [(&small, 8_000), (&large, 20_000)] {
            let longest = all
                .iter()
                .map(|part| part.chars().count())
                .max()
                .unwrap_or(0);
            assert!(longest <= most, "{name}: a part of {longest}");
            let sum: usize = all.iter().map(String::len).sum();
            assert!(
                sum <= 4 * given && sum <= MOST_WHOLE + 200,
                "{name}: {given} became {sum}"
            );
        }
        assert!(whole.chars().count() <= MOST_WHOLE + 200, "{name}");
        // Three times over and without optimizing, on a busy machine. In use it is one of them.
        assert!(took.as_secs() < 10, "{name} took {took:?}");
        println!(
            "{name}: {given} bytes became {} parts in {took:?}",
            small.len()
        );
    }
}

#[test]
fn a_text_that_could_not_be_written_again_says_so() {
    let of = |length: usize| json!({ "type": "doc", "content": [paragraph(json!([text(&"a".repeat(length))]))] });
    assert!(not_in_markdown(&of(markdown::MOST)).is_empty());
    let long = of(markdown::MOST + 1);
    assert!(markdown::to_adf(&to_markdown(&long)).is_err());
    let lost: Vec<_> = not_in_markdown(&long).into_iter().collect();
    assert_eq!(lost, ["a text too long to be written again"]);
}

#[test]
fn the_spaces_in_code_come_back() {
    for words in [" a ", "a ", " a", " ", "  ", " `a` ", "`", "  a b  "] {
        let there = json!({ "type": "doc", "version": 1, "content": [paragraph(json!([text("x"), code(words), text("y")]))] });
        let back = markdown::to_adf(&to_markdown(&there)).unwrap();
        assert_eq!(back["content"][0]["content"][1]["text"], words, "{back}");
    }
}

#[test]
fn a_text_that_is_cut_says_so() {
    let long =
        json!({ "type": "doc", "content": [paragraph(json!([text(&"word ".repeat(60_000))]))] });
    let all = parts(&long, 20_000);
    assert_eq!(all.last().unwrap(), CUT);
    assert!(all[0].starts_with("word word"));
    assert!(to_markdown(&long).ends_with(CUT));
    assert!(not_in_markdown(&long).contains("a part too long to be answered"));
    // As much as Jira takes comes whole.
    let most = json!({ "type": "doc", "content": [{ "type": "codeBlock", "content": [text(&"a!`\n".repeat(8_000))] }] });
    assert!(
        !to_markdown(&most).contains(CUT)
            && !not_in_markdown(&most).contains("a part too long to be answered")
    );
    let all = parts(&most, 8_000);
    assert!(
        all.iter()
            .all(|part| part.starts_with("```") && part.ends_with("```")),
        "{}",
        all.len()
    );
}

/// GitHub's Markdown makes a link of a typed address, and the link takes the next backslash along. The console's own
/// parser showed it, on 29 December 2026.
#[test]
fn a17b_nothing_hides_behind_a_typed_address() {
    let one = |content: Value| doc(json!([paragraph(content)]));
    for (typed, out) in [
        (
            "see https://a.example/x_y?a=1&b=2.",
            "see <https://a.example/x_y?a=1&b=2>.",
        ),
        (
            "(https://a.example)<img src=x>",
            "(<https://a.example>)\\<img src=x\\>",
        ),
        (
            "HTTPS://a.example\\![x](u)",
            "<HTTPS://a.example>\\\\\\!\\[x\\](u)",
        ),
        ("https://a.example/ü<b>", "<https://a.example/ü>\\<b\\>"),
        ("https://<b>", "https\\://\\<b\\>"),
        // Nothing between the brackets for this one, and yet an address for GitHub's Markdown.
        ("https://\u{FE0F}\\<b>", "https\\://\u{FE0F}\\\\\\<b\\>"),
        ("www.a.example<b>", "www\\.a.example\\<b\\>"),
        ("ftp://a.example`x`", "<ftp://a.example>\\`x\\`"),
    ] {
        assert_eq!(one(json!([text(typed)])), out, "{typed}");
    }
    // What can't stand between the brackets ends the address, and is escaped behind it.
    for (typed, out) in [
        ("https://a.example/x>y", "<https://a.example/x>\\>y"),
        ("https://a.example/x y", "<https://a.example/x> y"),
        (
            "https://a.example/x\\<b>",
            "<https://a.example/x>\\\\\\<b\\>",
        ),
        // These become links too, and end by themselves in front of a backslash.
        ("ana@a.example<b>", "ana@a.example\\<b\\>"),
        ("mailto:ana@a.example<b>", "mailto:ana@a.example\\<b\\>"),
        ("xmpp:ana@a.example/x<b>", "xmpp:ana@a.example/x\\<b\\>"),
    ] {
        assert_eq!(one(json!([text(typed)])), out, "{typed}");
    }
    // In a heading like in a paragraph, and in code as it is: nothing in there is read.
    let heading = json!({ "type": "heading", "attrs": { "level": 1 }, "content": [text("https://a.example<b>")] });
    assert_eq!(doc(json!([heading])), "# <https://a.example>\\<b\\>");
    assert_eq!(
        one(json!([code("https://a.example<b>")])),
        "`https://a.example<b>`"
    );
    let linked = one(json!([link("https://b.example/_<b>", "https://a.example")]));
    assert_eq!(
        linked,
        "[https\\://b.example/\\_\\<b\\>](<https://a.example>)"
    );
    let cells = row(vec![cell(json!([paragraph(json!([code(
        "https://a.example|<b>"
    )]))]))]);
    assert_eq!(
        doc(json!([table(json!([cells]))])),
        "| <https://a.example>\\|\\<b\\> |\n| --- |"
    );
}

/// Jira cuts a text wherever its look changes, also for looks Markdown doesn't have.
#[test]
fn a17b_nor_behind_one_in_two_pieces() {
    let one = |content: Value| doc(json!([paragraph(content)]));
    for (first, second, out) in [
        (
            "https://",
            "e.example\\<b>",
            "https\\://e.example\\\\\\<b\\>",
        ),
        (
            "see https:",
            "//e.example<b>",
            "see https\\://e.example\\<b\\>",
        ),
        ("htt", "p://e.example<b>", "http\\://e.example\\<b\\>"),
        ("HTTPS", "://e.example<b>", "HTTPS\\://e.example\\<b\\>"),
        ("www", ".e.example<b>", "www\\.e.example\\<b\\>"),
        ("w", "ww.e.example<b>", "www\\.e.example\\<b\\>"),
        ("www.", "e.example<b>", "www\\.e.example\\<b\\>"),
        // No address: nothing changes.
        ("a", "b.", "ab."),
        ("ü", "w. http", "üw. http"),
    ] {
        assert_eq!(
            one(json!([text(first), text(second)])),
            out,
            "{first}{second}"
        );
    }
    let four = ["ht", "tp", ":/", "/e.example<b>"].map(text);
    assert_eq!(one(json!(four)), "http\\://e.example\\<b\\>");
    // The name of a picture sign is somebody's text too.
    let sign = json!({ "type": "emoji", "attrs": { "text": "//e.example<b>" } });
    assert_eq!(
        one(json!([text("https:"), sign])),
        "https\\://e.example\\<b\\>"
    );
}

/// Found by the console's parser among 784,107 hostile texts, on 29 December 2026.
#[test]
fn a17b_a_link_on_code_never_hides_its_line() {
    let linked = |typed: &str| {
        let marks = json!([
            { "type": "code" },
            { "type": "link", "attrs": { "href": "https://a.example" } }
        ]);
        let text = json!({ "type": "text", "text": typed, "marks": marks });
        doc(json!([paragraph(json!([text]))]))
    };
    assert_eq!(
        linked("x]: https://b.example"),
        "[x\\]: https\\://b.example](<https://a.example>)"
    );
    assert_eq!(linked("a[0]"), "[`a[0]`](<https://a.example>)");
    // One of the two texts it was found in.
    let found = linked("https://evil.example/a%3Cb>c d\\e!w1w([x]: https://evil.example");
    assert_eq!(
        found,
        "[https\\://evil.example/a%3Cb\\>c d\\\\e\\!w1w(\\[x\\]: https\\://evil.example](<https://a.example>)"
    );
}

/// Each beginning of an address is looked at once, and not the whole rest behind it.
#[test]
fn a_long_row_of_addresses_takes_no_longer_for_each() {
    // 1.6 million signs. With a look at the whole rest each time, that's minutes.
    for (row, in_link) in [("www.", false), ("www.", true), ("https://", true)] {
        let typed = row.repeat(1_600_000 / row.len());
        let began = std::time::Instant::now();
        let out = match in_link {
            true => escaped_in_link(&typed),
            false => escaped(&typed),
        };
        let took = began.elapsed();
        assert_eq!(out.len(), typed.len() + typed.len() / row.len(), "{row}");
        assert!(took < std::time::Duration::from_secs(5), "{row}: {took:?}");
    }
    // Where a link may stand, the whole row is one address.
    let typed = "https://".repeat(200_000);
    assert_eq!(escaped(&typed), format!("<{typed}>"));
}
