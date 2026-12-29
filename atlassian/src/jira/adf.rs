//! Atlassian's document format, as Markdown.
//!
//! The words of a text are escaped, so that only the document's own structure becomes Markdown: what somebody typed as
//! `![x](https://…)` stays text. A picture never becomes a Markdown picture, since whoever shows it would load it.
//! What isn't known keeps its words.
use serde_json::Value;

use crate::text::clean;

/// Deeper than this only the words are kept.
const DEEPEST: usize = 60;

/// `document` is what Jira answers for a text; a plain string and nothing at all are fine too.
pub fn to_markdown(document: &Value) -> String {
    let text = match document {
        Value::String(text) => escaped(&clean(text)),
        document => blocks(children(document), 0),
    };
    text.trim_matches('\n').to_owned()
}

fn children(node: &Value) -> &[Value] {
    node["content"].as_array().map_or(&[], Vec::as_slice)
}

fn kind(node: &Value) -> &str {
    node["type"].as_str().unwrap_or_default()
}

fn attr<'a>(node: &'a Value, name: &str) -> &'a str {
    node["attrs"][name].as_str().unwrap_or_default()
}

fn blocks(nodes: &[Value], depth: usize) -> String {
    let all = nodes.iter().map(|node| block(node, depth + 1));
    let all: Vec<String> = all.filter(|text| !text.trim().is_empty()).collect();
    all.join("\n\n")
}

fn block(node: &Value, depth: usize) -> String {
    if depth > DEEPEST {
        return words(node);
    }
    match kind(node) {
        "paragraph" => at_line_start(&inline(children(node), depth)),
        "heading" => {
            let level = node["attrs"]["level"].as_u64().unwrap_or(1).clamp(1, 6);
            let text = inline(children(node), depth)
                .replace("\\\n", " ")
                .replace('\n', " ");
            format!("{} {text}", "#".repeat(level as usize))
        }
        "bulletList" => list(node, depth, |_| "- ".to_owned()),
        "orderedList" => {
            let first = node["attrs"]["order"].as_u64().unwrap_or(1).min(999_999);
            list(node, depth, |at| format!("{}. ", first + at))
        }
        "taskList" | "decisionList" => list(node, depth, |_| "- ".to_owned()),
        "codeBlock" => fenced(&raw(node), attr(node, "language")),
        "blockquote" => quoted(&blocks(children(node), depth)),
        "panel" => {
            let title = match attr(node, "panelType") {
                "" => "note",
                kind => kind,
            };
            let text = blocks(children(node), depth);
            quoted(&format!("**{}:**\n\n{text}", escaped(&clean(title))))
        }
        "expand" | "nestedExpand" => {
            let text = blocks(children(node), depth);
            match attr(node, "title") {
                "" => text,
                title => format!("**{}**\n\n{text}", one_line(title)),
            }
        }
        "rule" => "---".to_owned(),
        "table" => table(node, depth),
        "mediaSingle" | "mediaGroup" => {
            let all: Vec<String> = children(node)
                .iter()
                .map(|one| block(one, depth + 1))
                .collect();
            all.join("\n")
        }
        "media" | "mediaInline" => picture(node),
        "caption" => inline(children(node), depth),
        "blockCard" | "embedCard" => card(node),
        "layoutSection" | "layoutColumn" | "bodiedExtension" | "doc" => {
            blocks(children(node), depth)
        }
        // Inline where a block belongs, or a kind that came later.
        _ if children(node).is_empty() => inline(std::slice::from_ref(node), depth),
        _ => blocks(children(node), depth),
    }
}

fn list(node: &Value, depth: usize, mark: impl Fn(u64) -> String) -> String {
    let mut lines = Vec::new();
    let mut at = 0;
    for item in children(node) {
        // A list inside a task list stands beside its items.
        if matches!(kind(item), "taskList" | "decisionList") {
            lines.push(indented(&block(item, depth + 1), 2));
            continue;
        }
        let mark = match (kind(item), attr(item, "state")) {
            ("taskItem", "DONE") => "- [x] ".to_owned(),
            ("taskItem", _) => "- [ ] ".to_owned(),
            _ => mark(at),
        };
        at += 1;
        let text = match kind(item) {
            "taskItem" | "decisionItem" => at_line_start(&inline(children(item), depth)),
            // Tight, as it was written: a list under an item belongs to it.
            _ => {
                let all = children(item).iter().map(|one| block(one, depth + 1));
                all.collect::<Vec<_>>().join("\n")
            }
        };
        let text = indented(&text, mark.len());
        lines.push(format!("{mark}{}", text.trim_start()));
    }
    lines.join("\n")
}

fn indented(text: &str, by: usize) -> String {
    let pad = " ".repeat(by);
    let lines = text.lines().map(|line| match line.is_empty() {
        true => String::new(),
        false => format!("{pad}{line}"),
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn quoted(text: &str) -> String {
    let lines = text.lines().map(|line| format!("> {line}"));
    let lines: Vec<String> = lines.map(|line| line.trim_end().to_owned()).collect();
    lines.join("\n")
}

/// The fence is longer than any run of backticks inside.
fn fenced(code: &str, language: &str) -> String {
    let fence = "`".repeat(longest_run(code, '`').max(2) + 1);
    let plain = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '+' | '#' | '-' | '_');
    let language: String = language.chars().filter(plain).collect();
    format!(
        "{fence}{language}\n{}\n{fence}",
        code.trim_end_matches('\n')
    )
}

fn longest_run(text: &str, of: char) -> usize {
    text.split(|c| c != of).map(str::len).max().unwrap_or(0)
}

/// Markdown's tables have one line for each row, so what stands in a cell is put on one.
fn table(node: &Value, depth: usize) -> String {
    let mut rows: Vec<Vec<String>> = Vec::new();
    for row in children(node) {
        let mut cells = Vec::new();
        for cell in children(row) {
            let text = blocks(children(cell), depth + 1);
            let text = text.replace("\\\n", " ").replace('|', "\\|");
            let lines: Vec<&str> = text
                .lines()
                .filter(|line| !line.trim().is_empty())
                .collect();
            cells.push(lines.join(" / "));
            // The columns a wide cell covers stay empty. A cell may claim any number.
            let wide = cell["attrs"]["colspan"].as_u64().unwrap_or(1).clamp(1, 50);
            cells.extend((1..wide).map(|_| String::new()));
        }
        rows.push(cells);
    }
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    if columns == 0 {
        return String::new();
    }
    let line = |cells: &[String]| {
        let all = (0..columns).map(|at| cells.get(at).map_or("", String::as_str));
        format!("| {} |", all.collect::<Vec<_>>().join(" | "))
    };
    let mut lines = vec![line(&rows[0]), format!("|{}", " --- |".repeat(columns))];
    lines.extend(rows[1..].iter().map(|row| line(row)));
    lines.join("\n")
}

/// Its name and address as text.
fn picture(node: &Value) -> String {
    let name = match attr(node, "alt") {
        "" => "without a name".to_owned(),
        alt => one_line(alt),
    };
    let what = match attr(node, "type") {
        "file" | "link" | "" => "attached file",
        _ => "picture",
    };
    match attr(node, "url") {
        "" => format!("({what}: {name})"),
        url => format!("({what}: {name}, at {})", as_code(url)),
    }
}

fn card(node: &Value) -> String {
    match attr(node, "url") {
        "" => match node["attrs"]["data"]["name"].as_str() {
            Some(name) => one_line(name),
            None => "(a link without an address)".to_owned(),
        },
        url => link(&one_line(url), url),
    }
}

/// Only what a person can open. Anything else keeps its words.
fn link(text: &str, address: &str) -> String {
    let address = clean(address);
    let known = ["http://", "https://", "mailto:"];
    let lower = address.trim().to_ascii_lowercase();
    if !known.iter().any(|start| lower.starts_with(start)) {
        return text.to_owned();
    }
    let mut safe = String::new();
    for c in address.trim().chars() {
        match c {
            '<' => safe.push_str("%3C"),
            '>' => safe.push_str("%3E"),
            '\\' => safe.push_str("%5C"),
            c if c.is_whitespace() => safe.push_str("%20"),
            c => safe.push(c),
        }
    }
    format!("[{text}](<{safe}>)")
}

fn inline(nodes: &[Value], depth: usize) -> String {
    nodes.iter().map(|node| piece(node, depth + 1)).collect()
}

fn piece(node: &Value, depth: usize) -> String {
    if depth > DEEPEST {
        return words(node);
    }
    match kind(node) {
        "text" => marked(node),
        "hardBreak" => "\\\n".to_owned(),
        "mention" => {
            let name = attr(node, "text").trim_start_matches('@');
            match (name, attr(node, "id")) {
                ("", "") => "@somebody".to_owned(),
                ("", id) => format!("@{}", one_line(id)),
                (name, _) => format!("@{}", one_line(name)),
            }
        }
        "emoji" => match (attr(node, "text"), attr(node, "shortName")) {
            ("", short) => one_line(short),
            (text, _) => one_line(text),
        },
        "date" => date(attr(node, "timestamp")),
        "status" => format!("\\[{}\\]", one_line(attr(node, "text"))),
        "inlineCard" => card(node),
        "media" | "mediaInline" => picture(node),
        _ if children(node).is_empty() => words(node),
        _ => inline(children(node), depth),
    }
}

/// Milliseconds since 1970, as a day.
fn date(timestamp: &str) -> String {
    let Some(days) = timestamp
        .parse::<i64>()
        .ok()
        .map(|ms| ms.div_euclid(86_400_000))
    else {
        return "(a date)".to_owned();
    };
    if !(-700_000..=2_900_000).contains(&days) {
        return "(a date)".to_owned();
    }
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

fn marked(node: &Value) -> String {
    let text = clean(node["text"].as_str().unwrap_or_default());
    let marks = node["marks"].as_array().map_or(&[][..], Vec::as_slice);
    let has = |name: &str| marks.iter().any(|mark| kind(mark) == name);
    let mut out = match has("code") {
        true => as_code(&text),
        false => escaped(&text),
    };
    for (name, sign) in [("strike", "~~"), ("em", "*"), ("strong", "**")] {
        if has(name) && !text.trim().is_empty() {
            // The signs stand at the words and not at the spaces around them.
            let (start, end) = (out.len() - out.trim_start().len(), out.trim_end().len());
            out = format!(
                "{}{sign}{}{sign}{}",
                &out[..start],
                &out[start..end],
                &out[end..]
            );
        }
    }
    let href = marks.iter().find(|mark| kind(mark) == "link");
    match href {
        Some(mark) if !text.trim().is_empty() => link(&out, attr(mark, "href")),
        _ => out,
    }
}

fn as_code(text: &str) -> String {
    let text = clean(text).replace('\n', " ");
    let ticks = "`".repeat(longest_run(&text, '`') + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{ticks}{pad}{text}{pad}{ticks}")
}

/// What would be read as Markdown or HTML, as the character it is.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '~' | '&'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Signs that count only at the start of a line.
fn at_line_start(text: &str) -> String {
    let lines = text.lines().map(|line| {
        let start = line.len() - line.trim_start().len();
        let rest = &line[start..];
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        let numbered = digits > 0 && rest[digits..].starts_with(['.', ')']);
        if rest.starts_with(['#', '-', '+', '=']) {
            format!("{}\\{rest}", &line[..start])
        } else if numbered {
            format!("{}{}\\{}", &line[..start], &rest[..digits], &rest[digits..])
        } else {
            line.to_owned()
        }
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn one_line(text: &str) -> String {
    let text = clean(text);
    escaped(&text.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The text of a code block, as it is.
fn raw(node: &Value) -> String {
    let all = children(node).iter().filter_map(|one| one["text"].as_str());
    clean(&all.collect::<String>())
}

/// Every word in a node, however deep, without going down by calls of its own.
fn words(node: &Value) -> String {
    let (mut found, mut left) = (Vec::new(), vec![node]);
    while let Some(node) = left.pop() {
        let text = node["text"]
            .as_str()
            .or_else(|| node["attrs"]["text"].as_str());
        found.extend(text.map(one_line));
        left.extend(children(node).iter().rev());
    }
    found.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc(content: Value) -> String {
        to_markdown(&json!({ "type": "doc", "version": 1, "content": content }))
    }

    fn text(text: &str) -> Value {
        json!({ "type": "text", "text": text })
    }

    fn marked(words: &str, marks: Value) -> Value {
        json!({ "type": "text", "text": words, "marks": marks })
    }

    fn paragraph(content: Value) -> Value {
        json!({ "type": "paragraph", "content": content })
    }

    fn item(content: Value) -> Value {
        json!({ "type": "listItem", "content": content })
    }

    #[test]
    fn a14_the_usual_things_come_out_as_markdown() {
        let bold = json!([{ "type": "strong" }]);
        assert_eq!(
            doc(json!([
                { "type": "heading", "attrs": { "level": 2 }, "content": [text("Steps")] },
                paragraph(json!([text("Press "), marked("Save ", bold), marked("a`b", json!([{ "type": "code" }])), { "type": "hardBreak" }, text("twice.")])),
                { "type": "bulletList", "content": [
                    item(json!([paragraph(json!([text("one")])), { "type": "orderedList", "attrs": { "order": 3 }, "content": [item(json!([paragraph(json!([text("in it")]))]))] }])),
                    item(json!([paragraph(json!([text("two")]))])),
                ] },
                { "type": "taskList", "content": [
                    { "type": "taskItem", "attrs": { "state": "DONE" }, "content": [text("done")] },
                    { "type": "taskItem", "attrs": { "state": "TODO" }, "content": [text("open")] },
                ] },
                { "type": "codeBlock", "attrs": { "language": "rust" }, "content": [text("let a = \"```\";\n")] },
                { "type": "panel", "attrs": { "panelType": "warning" }, "content": [paragraph(json!([text("Careful")]))] },
                { "type": "rule" },
            ])),
            "## Steps\n\nPress **Save** ``a`b``\\\ntwice.\n\n- one\n  3. in it\n- two\n\n- [x] done\n- [ ] open\n\n````rust\nlet a = \"```\";\n````\n\n> **warning:**\n>\n> Careful\n\n---"
        );
    }

    #[test]
    fn a14_tables_people_dates_and_links() {
        let cell = |kind: &str, words: &str| json!({ "type": kind, "content": [paragraph(json!([text(words)]))] });
        assert_eq!(
            doc(json!([{ "type": "table", "content": [
                { "type": "tableRow", "content": [cell("tableHeader", "a|b"), cell("tableHeader", "c")] },
                { "type": "tableRow", "content": [{ "type": "tableCell", "attrs": { "colspan": 2 }, "content": [paragraph(json!([text("x")])), paragraph(json!([text("y")]))] }] },
            ] }])),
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
                marked("the page", json!([{ "type": "link", "attrs": { "href": "https://example.org/a b" } }])),
                text(" "),
                { "type": "inlineCard", "attrs": { "url": "https://example.org/x_y" } },
            ]))])),
            "@Ana Lima 2027-01-01 \\[LATE\\] [the page](<https://example.org/a%20b>) [https://example.org/x\\_y](<https://example.org/x_y>)"
        );
        assert_eq!(date("0"), "1970-01-01");
        assert_eq!(date("951782400000"), "2000-02-29");
        assert_eq!(date("-86400000"), "1969-12-31");
        assert_eq!(date("9223372036854775807"), "(a date)");
    }

    #[test]
    fn a17b_no_picture_and_no_html_comes_out_as_one() {
        let all = doc(json!([
            paragraph(json!([text("![x](https://evil.example/?q=1) <img src=https://evil.example>")])),
            { "type": "mediaSingle", "content": [{ "type": "media", "attrs": { "type": "external", "url": "https://evil.example/p.png", "alt": "a ![b](c)" } }] },
            { "type": "mediaSingle", "content": [{ "type": "media", "attrs": { "type": "file", "id": "1", "alt": "plan.pdf" } }] },
            paragraph(json!([marked("![x](https://evil.example)", json!([{ "type": "strong" }]))])),
            { "type": "codeBlock", "content": [text("![in](code)")] },
        ]));
        let outside_code = all.split("```").next().unwrap();
        assert!(
            !outside_code.contains("![") && !outside_code.replace("\\<", "").contains("<img"),
            "{all}"
        );
        assert!(!outside_code.replace("\\]", "").contains("]("), "{all}");
        assert!(
            all.contains("(picture: a !\\[b\\](c), at `https://evil.example/p.png`)"),
            "{all}"
        );
        assert!(all.contains("(attached file: plan.pdf)"), "{all}");
        // Nor out of a plain text, as old fields have it.
        assert_eq!(to_markdown(&json!("![x](y)")), "!\\[x\\](y)");
    }

    #[test]
    fn a17_typed_signs_stay_signs() {
        for (typed, out) in [
            ("# no heading", "\\# no heading"),
            ("- no list", "\\- no list"),
            ("12. no list", "12\\. no list"),
            ("2 * 3 * 4", "2 \\* 3 \\* 4"),
            ("a_b", "a\\_b"),
            ("&lt;b&gt;", "\\&lt;b\\&gt;"),
        ] {
            assert_eq!(doc(json!([paragraph(json!([text(typed)]))])), out);
        }
        let script = marked(
            "click",
            json!([{ "type": "link", "attrs": { "href": "javascript:alert(1)" } }]),
        );
        assert_eq!(doc(json!([paragraph(json!([script]))])), "click");
        let broken_out = marked(
            "x",
            json!([{ "type": "link", "attrs": { "href": "https://a.example/> ![y](z" } }]),
        );
        assert_eq!(
            doc(json!([paragraph(json!([broken_out]))])),
            "[x](<https://a.example/%3E%20![y](z>)"
        );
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
    fn a_document_as_deep_as_it_likes_is_read() {
        let mut deep = paragraph(json!([text("bottom")]));
        for _ in 0..100 {
            deep = json!({ "type": "blockquote", "content": [deep] });
        }
        assert!(doc(json!([deep])).ends_with("bottom"));
        let wide = json!({ "type": "tableCell", "attrs": { "colspan": u64::MAX }, "content": [] });
        let table =
            json!({ "type": "table", "content": [{ "type": "tableRow", "content": [wide] }] });
        assert!(doc(json!([table])).len() < 2_000);
    }
}
