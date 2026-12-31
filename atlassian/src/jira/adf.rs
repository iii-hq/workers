//! Atlassian's document format, as Markdown.
//!
//! The words of a text are escaped, so that only the document's own structure becomes Markdown: what somebody typed as
//! `![x](https://…)` stays text. A picture never becomes a Markdown picture, since whoever shows it would load it.
//! What isn't known keeps its words.
//!
//! A long document comes in parts, and each is safe by itself: none begins or ends inside of something.
//! `tests/hostile.rs` reads them as whoever shows them would.
use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::jira::markdown;
use crate::text::clean;

/// Deeper than this only the words are kept.
const DEEPEST: usize = 60;
/// A table's columns. What stands further right goes into the last one.
const MOST_COLUMNS: usize = 100;
/// Characters of a title, a name or a label inside a text.
const MOST_LABEL: usize = 300;
/// Characters of one text, all its parts together. Jira takes about 33,000 for a text.
const MOST_WHOLE: usize = 200_000;
/// What a text may come to with everything around its lines, by [`cost`]. Past that only its words are shown.
const MOST_COST: usize = 500_000;
/// Stands at the end of a text that was cut.
pub const CUT: &str = "(The rest is only in Jira: this text is too long to show whole.)";
/// Bytes of an address. A longer one is left out, and the text says so.
const MOST_ADDRESS: usize = 2_000;

/// Where something stands.
#[derive(Clone, Copy)]
struct At {
    depth: usize,
    /// In a table's cell, where a code span can end the cell and leave its rest outside. Code is escaped text there.
    in_cell: bool,
}

impl At {
    const TOP: Self = Self {
        depth: 0,
        in_cell: false,
    };

    fn deeper(self) -> Self {
        Self {
            depth: self.depth + 1,
            ..self
        }
    }
}

/// `document` is what Jira answers for a text; a plain string and nothing at all are fine too.
///
/// Far more than Jira takes for a text is cut, and [`CUT`] says so.
pub fn to_markdown(document: &Value) -> String {
    let (whole, is_cut) = divided(document, MOST_WHOLE);
    let is_cut = is_cut || whole.len() > 1;
    let mut text = whole.into_iter().next().unwrap_or_default();
    if is_cut {
        text.push_str(&format!("\n\n{CUT}"));
    }
    text
}

/// The same in parts of at most `most` characters. What is longer than that by itself is split into several of its kind,
/// or, where what stands around it takes more room than its words, shown as words only.
pub fn parts(document: &Value, most: usize) -> Vec<String> {
    let (mut parts, is_cut) = divided(document, most);
    if is_cut {
        parts.push(CUT.to_owned());
    }
    parts
}

/// Whether [`to_markdown`] can't show all of it.
fn is_too_long(document: &Value) -> bool {
    let (parts, is_cut) = divided(document, MOST_WHOLE);
    is_cut || parts.len() > 1
}

fn divided(document: &Value, most: usize) -> (Vec<String>, bool) {
    let document = as_document(document);
    let mut parts = Parts {
        most,
        left: MOST_WHOLE,
        is_cut: false,
        done: Vec::new(),
        length: 0,
    };
    match cost(&document) > MOST_COST {
        true => parts.words_of(&document),
        false => {
            for node in children(&document) {
                parts.divide(node, block(node, At::TOP));
            }
        }
    }
    (parts.done, parts.is_cut)
}

/// About how many characters a document comes to, without making them: hostile ones can be a hundred times as long as
/// what is in them. Each line repeats the signs of everything it stands in.
fn cost(document: &Value) -> usize {
    let (mut cost, mut left) = (0_usize, vec![(document, 0)]);
    while let Some((node, depth)) = left.pop() {
        let around = 4 * (depth + 1);
        let own = [
            node["text"].as_str().unwrap_or_default(),
            attr(node, "title"),
            attr(node, "text"),
        ];
        for text in own {
            let lines = text.bytes().filter(|byte| *byte == b'\n').count();
            cost += 2 * text.len() + lines * around;
        }
        cost += 2 * around;
        // A row can be as wide as the widest one of its table.
        if kind(node) == "tableRow" {
            cost += 3 * MOST_COLUMNS;
        }
        if cost > MOST_COST {
            return cost;
        }
        left.extend(children(node).iter().map(|child| (child, depth + 1)));
    }
    cost
}

struct Parts {
    most: usize,
    /// Characters that may still come.
    left: usize,
    is_cut: bool,
    done: Vec<String>,
    /// Of the last part.
    length: usize,
}

impl Parts {
    /// `text` is what `node` comes to.
    fn divide(&mut self, node: &Value, text: String) {
        if self.is_cut || text.trim().is_empty() {
            return;
        }
        let length = text.chars().count();
        if length <= self.most {
            self.put(text, length);
            return;
        }
        if let Some((first, second)) = halves(node) {
            let (one, other) = (block(&first, At::TOP), block(&second, At::TOP));
            let both = one.chars().count() + other.chars().count();
            // Each half repeats what stands around it. When that is much, it would be repeated again and again.
            if both <= length + length / 4 {
                self.divide(&first, one);
                self.divide(&second, other);
                return;
            }
        }
        self.words_of(node);
    }

    fn words_of(&mut self, node: &Value) {
        let (words, is_more) = raw_words(node, self.left);
        let words: Vec<char> = words.chars().collect();
        // Escaped, each can take two, and one more stands at the start of a line.
        let most = (self.most / 2).saturating_sub(1).max(1);
        let mut from = 0;
        while from < words.len() && !self.is_cut {
            let mut to = (from + most).min(words.len());
            if to < words.len() {
                let end = words[from..to].iter().rposition(|c| *c == ' ');
                to = end
                    .filter(|end| *end > most / 2)
                    .map_or(to, |end| from + end + 1);
            }
            let piece: String = words[from..to].iter().collect();
            let piece = at_line_start(&escaped(piece.trim()));
            if !piece.is_empty() {
                let length = piece.chars().count();
                self.put(piece, length);
            }
            from = to;
        }
        self.is_cut |= is_more;
    }

    fn put(&mut self, text: String, length: usize) {
        if length > self.left {
            self.is_cut = true;
            return;
        }
        self.left -= length;
        match self.done.last_mut() {
            Some(last) if self.length + 2 + length <= self.most => {
                last.push_str("\n\n");
                last.push_str(&text);
                self.length += 2 + length;
            }
            _ => {
                self.done.push(text);
                self.length = length;
            }
        }
    }
}

/// A plain string is a paragraph for each of its lines.
fn as_document(document: &Value) -> Value {
    let Value::String(text) = document else {
        return document.clone();
    };
    let line =
        |text: &str| json!({ "type": "paragraph", "content": [{ "type": "text", "text": text }] });
    json!({ "type": "doc", "content": text.lines().map(line).collect::<Vec<_>>() })
}

/// What `document` holds that doesn't come back when its Markdown is written again. In words for a person.
pub fn not_in_markdown(document: &Value) -> BTreeSet<&'static str> {
    let (mut lost, mut left) = (BTreeSet::new(), vec![document]);
    if is_too_long(document) {
        lost.insert("a part too long to be answered");
    } else if to_markdown(document).chars().count() > markdown::MOST {
        lost.insert("a text too long to be written again");
    }
    while let Some(node) = left.pop() {
        let what = match kind(node) {
            "media" | "mediaInline" | "mediaSingle" | "mediaGroup" | "caption" => {
                Some("pictures and files")
            }
            "mention" => Some("mentions"),
            "panel" => Some("panels"),
            "expand" | "nestedExpand" => Some("fold-outs"),
            "taskList" | "taskItem" | "decisionList" | "decisionItem" => Some("checkboxes"),
            "status" => Some("status labels"),
            "date" => Some("dates"),
            "inlineCard" | "blockCard" | "embedCard" => Some("link cards"),
            // One that is a character of its own is only text.
            "emoji" if matches!(attr(node, "text").chars().next(), None | Some(':')) => {
                Some("emoji of the site")
            }
            "tableCell" | "tableHeader" if !is_simple_cell(node) => {
                Some("tables with merged cells, or with more than words in one")
            }
            "table" if !has_its_headers_on_top(node) => {
                Some("tables with their headers elsewhere than in the whole first row")
            }
            "text" if has_other_marks(node) => Some("colours, underlines or special links"),
            "doc" | "paragraph" | "heading" | "bulletList" | "orderedList" | "listItem"
            | "blockquote" | "codeBlock" | "rule" | "table" | "tableRow" | "tableCell"
            | "tableHeader" | "text" | "hardBreak" | "emoji" => None,
            // Nothing at all, and a plain string.
            "" if children(node).is_empty() => None,
            _ => Some("other parts only Jira knows"),
        };
        lost.extend(what);
        left.extend(children(node));
    }
    lost
}

fn is_simple_cell(cell: &Value) -> bool {
    let is_single = |name: &str| cell["attrs"][name].as_u64().unwrap_or(1) == 1;
    let is_code = |node: &Value| {
        let marks = node["marks"].as_array().into_iter().flatten();
        marks.into_iter().any(|mark| kind(mark) == "code")
    };
    let is_words = match children(cell) {
        [] => true,
        [one] => {
            let inside = children(one);
            kind(one) == "paragraph"
                && !inside
                    .iter()
                    .any(|node| is_code(node) || kind(node) == "hardBreak")
        }
        _ => false,
    };
    is_single("colspan") && is_single("rowspan") && is_words
}

/// The only headers a table in Markdown has.
fn has_its_headers_on_top(table: &Value) -> bool {
    children(table).iter().enumerate().all(|(row, cells)| {
        let mut cells = children(cells).iter();
        cells.all(|cell| (kind(cell) == "tableHeader") == (row == 0))
    })
}

fn has_other_marks(node: &Value) -> bool {
    let mut marks = node["marks"].as_array().into_iter().flatten();
    marks.any(|mark| match kind(mark) {
        "strong" | "em" | "strike" | "code" => false,
        "link" => safe_address(attr(mark, "href")).is_none(),
        _ => true,
    })
}

/// Two of the same kind with half of what is in it each. `None`: there is nothing to divide.
fn halves(node: &Value) -> Option<(Value, Value)> {
    if let Some(text) = node["text"].as_str() {
        let all: Vec<char> = text.chars().collect();
        if all.len() < 2 {
            return None;
        }
        // At a line's or a word's end near the middle, if there is one.
        let (middle, near) = (all.len() / 2, all.len() / 4);
        let end = |wanted: fn(&char) -> bool| {
            let found = all[middle - near..middle].iter().rposition(wanted);
            found.map(|at| middle - near + at + 1)
        };
        let at = end(|c| *c == '\n')
            .or_else(|| end(|c| c.is_whitespace()))
            .unwrap_or(middle);
        let with = |part: &[char]| {
            let mut half = node.clone();
            half["text"] = json!(part.iter().collect::<String>());
            half
        };
        return Some((with(&all[..at]), with(&all[at..])));
    }
    let with = |content: Vec<Value>| {
        let mut half = node.clone();
        half["content"] = Value::Array(content);
        half
    };
    match children(node) {
        [] => None,
        [one] => {
            let (first, second) = halves(one)?;
            Some((with(vec![first]), with(vec![second])))
        }
        all => {
            let (first, second) = all.split_at(all.len() / 2);
            let mut rest = with(second.to_vec());
            if kind(node) == "orderedList" {
                rest["attrs"] = json!({ "order": first_number(node) + first.len() as u64 });
            }
            Some((with(first.to_vec()), rest))
        }
    }
}

fn first_number(node: &Value) -> u64 {
    // Longer numbers are no list in Markdown.
    node["attrs"]["order"].as_u64().unwrap_or(1).min(9_999_999)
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

fn blocks(nodes: &[Value], at: At) -> String {
    let all = nodes.iter().map(|node| block(node, at.deeper()));
    let all: Vec<String> = all.filter(|text| !text.trim().is_empty()).collect();
    all.join("\n\n")
}

fn block(node: &Value, at: At) -> String {
    if at.depth > DEEPEST {
        return at_line_start(&words(node));
    }
    match kind(node) {
        "paragraph" => at_line_start(&inline(children(node), at)),
        "heading" => {
            let level = node["attrs"]["level"].as_u64().unwrap_or(1).clamp(1, 6);
            let text = inline(children(node), at).replace("\\\n", " ");
            format!("{} {text}", "#".repeat(level as usize))
        }
        "orderedList" => {
            let first = first_number(node);
            list(node, at, |nth| format!("{}. ", first + nth))
        }
        "bulletList" | "taskList" | "decisionList" => list(node, at, |_| "- ".to_owned()),
        "codeBlock" if at.in_cell => escaped(&clean(&raw(node))),
        "codeBlock" => fenced(&clean(&raw(node)), attr(node, "language")),
        "blockquote" => quoted(&blocks(children(node), at)),
        "panel" => {
            let title = match label(attr(node, "panelType")) {
                kind if kind.is_empty() => "note".to_owned(),
                kind => kind,
            };
            quoted(&format!("**{title}:**\n\n{}", blocks(children(node), at)))
        }
        "expand" | "nestedExpand" => {
            let text = blocks(children(node), at);
            match label(attr(node, "title")) {
                title if title.is_empty() => text,
                title => format!("**{title}**\n\n{text}"),
            }
        }
        "rule" => "---".to_owned(),
        "table" => table(node, at),
        "mediaSingle" | "mediaGroup" => {
            let all = children(node).iter().map(|one| block(one, at.deeper()));
            all.collect::<Vec<_>>().join("\n")
        }
        "media" | "mediaInline" => picture(node, at),
        "caption" => at_line_start(&inline(children(node), at)),
        "blockCard" | "embedCard" => card(node),
        // Inline where a block belongs, or a kind that came later.
        _ if children(node).is_empty() => at_line_start(&piece(node, at)),
        _ => blocks(children(node), at),
    }
}

fn list(node: &Value, at: At, mark: impl Fn(u64) -> String) -> String {
    let mut lines = Vec::new();
    let mut nth = 0;
    for item in children(node) {
        // A list inside a task list stands beside its items.
        if matches!(kind(item), "taskList" | "decisionList") {
            lines.push(indented(&block(item, at.deeper()), 2));
            continue;
        }
        let mark = match (kind(item), attr(item, "state")) {
            ("taskItem", "DONE") => "- [x] ".to_owned(),
            ("taskItem", _) => "- [ ] ".to_owned(),
            _ => mark(nth),
        };
        nth += 1;
        let text = match kind(item) {
            "taskItem" | "decisionItem" => at_line_start(&inline(children(item), at)),
            _ => item_text(children(item), at),
        };
        let text = indented(&text, mark.len());
        lines.push(format!("{mark}{}", text.trim_start()));
    }
    lines.join("\n")
}

/// Tight where Markdown still sees the list that follows a text. A numbered one has to begin with 1 for that.
fn item_text(nodes: &[Value], at: At) -> String {
    let mut out = String::new();
    for node in nodes {
        let text = block(node, at.deeper());
        if text.trim().is_empty() {
            continue;
        }
        if !out.is_empty() {
            let is_tight = match kind(node) {
                "bulletList" | "taskList" | "decisionList" => true,
                "orderedList" => first_number(node) == 1,
                _ => false,
            };
            out.push_str(if is_tight { "\n" } else { "\n\n" });
        }
        out.push_str(&text);
    }
    out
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
    let language: String = language.chars().filter(plain).take(40).collect();
    let code = code.trim_end_matches('\n');
    format!("{fence}{language}\n{code}\n{fence}")
}

fn longest_run(text: &str, of: char) -> usize {
    text.split(|c| c != of).map(str::len).max().unwrap_or(0)
}

/// Markdown's tables have one line for each row, so what stands in a cell is put on one.
fn table(node: &Value, at: At) -> String {
    let at = At {
        in_cell: true,
        ..at.deeper()
    };
    let mut rows: Vec<Vec<String>> = Vec::new();
    for row in children(node) {
        let mut cells: Vec<String> = Vec::new();
        for cell in children(row) {
            let text = blocks(children(cell), at).replace("\\\n", "\n");
            let lines = text.lines().map(str::trim);
            let lines: Vec<&str> = lines.filter(|line| !line.is_empty()).collect();
            // Nothing in it is a code span, so this is the only sign that ends a cell.
            let text = lines.join(" / ").replace('|', "\\|");
            if cells.len() >= MOST_COLUMNS {
                let last = &mut cells[MOST_COLUMNS - 1];
                last.push_str(" / ");
                last.push_str(&text);
                continue;
            }
            cells.push(text);
            // The columns a wide cell covers stay empty. A cell may claim any number.
            let wide = cell["attrs"]["colspan"].as_u64().unwrap_or(1).min(50) as usize;
            let end = (cells.len() + wide.saturating_sub(1)).min(MOST_COLUMNS);
            cells.resize(end, String::new());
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
fn picture(node: &Value, at: At) -> String {
    let name = match label(attr(node, "alt")) {
        name if name.is_empty() => "without a name".to_owned(),
        name => name,
    };
    let what = match attr(node, "type") {
        "file" | "link" | "" => "attached file",
        _ => "picture",
    };
    let url = clean(attr(node, "url"));
    if url.len() > MOST_ADDRESS {
        return format!("({what}: {name}, at an address too long to show)");
    }
    match code(&url, at) {
        url if url.is_empty() => format!("({what}: {name})"),
        url => format!("({what}: {name}, at {url})"),
    }
}

fn card(node: &Value) -> String {
    let url = attr(node, "url");
    let name = match short(url) {
        url if url.is_empty() => short(node["attrs"]["data"]["name"].as_str().unwrap_or_default()),
        url => url,
    };
    match name.is_empty() {
        true => "(a link without an address)".to_owned(),
        false => link(&name, url),
    }
}

/// Only what a person can open. Anything else keeps its words.
fn link(text: &str, address: &str) -> String {
    match safe_address(address) {
        Some(address) => format!("[{}](<{address}>)", escaped_in_link(text)),
        None => escaped(text),
    }
}

/// An address that can stand between `<` and `>`. `None`: it isn't one to open, or too long.
fn safe_address(address: &str) -> Option<String> {
    let address = clean(address);
    let address = address.trim();
    let lower = address.to_ascii_lowercase();
    let known = ["http://", "https://", "mailto:"];
    if address.len() > MOST_ADDRESS || !known.iter().any(|start| lower.starts_with(start)) {
        return None;
    }
    let mut safe = String::new();
    for (at, c) in address.char_indices() {
        match c {
            '<' => safe.push_str("%3C"),
            '>' => safe.push_str("%3E"),
            '\\' => safe.push_str("%5C"),
            // It would pair with the next code span, and end a cell.
            '`' => safe.push_str("%60"),
            '|' => safe.push_str("%7C"),
            // Should the link around it ever not be one, this isn't a picture either.
            '[' if safe.ends_with('!') => safe.push_str("%5B"),
            '&' if is_entity(&address[at + 1..]) => safe.push_str("&amp;"),
            c if c.is_whitespace() => safe.push_str("%20"),
            c => safe.push(c),
        }
    }
    Some(safe)
}

/// Whether Markdown would read `&` and this as one character.
fn is_entity(rest: &str) -> bool {
    let named = |c: char| c.is_ascii_alphanumeric() || c == '#';
    let end = rest.find(|c| !named(c)).unwrap_or(rest.len());
    end > 0 && rest[end..].starts_with(';')
}

fn inline(nodes: &[Value], at: At) -> String {
    let mut out = String::new();
    for node in nodes {
        let next = piece(node, at.deeper());
        // Two code spans side by side would pair up differently.
        if out.ends_with('`') && next.starts_with('`') {
            out.push(' ');
        }
        let seam = out.len();
        out.push_str(&next);
        close_seam(&mut out, seam);
    }
    out
}

/// Two pieces, each without an address, can be one side by side: `https:` and `//evil.example`.
fn close_seam(out: &mut String, seam: usize) {
    for start in ADDRESS_STARTS {
        // Only where one begins before the seam and ends behind it. All of its signs are ASCII.
        let first = (seam + 1).saturating_sub(start.len());
        let found = (first..seam).find(|at| {
            out.as_bytes()
                .get(*at..*at + start.len())
                .is_some_and(|own| own.eq_ignore_ascii_case(start.as_bytes()))
        });
        if let Some(at) = found {
            out.insert(at + sign_at(start), '\\');
            return;
        }
    }
}

fn piece(node: &Value, at: At) -> String {
    if at.depth > DEEPEST {
        return words(node);
    }
    match kind(node) {
        "text" => marked(node, at),
        "hardBreak" => "\\\n".to_owned(),
        "mention" => {
            let name = label(attr(node, "text").trim_start_matches('@'));
            let name = if name.is_empty() {
                label(attr(node, "id"))
            } else {
                name
            };
            match name.is_empty() {
                true => "@somebody".to_owned(),
                false => format!("@{name}"),
            }
        }
        "emoji" => match label(attr(node, "text")) {
            text if text.is_empty() => label(attr(node, "shortName")),
            text => text,
        },
        "date" => date(attr(node, "timestamp")),
        "status" => format!("\\[{}\\]", label(attr(node, "text"))),
        "inlineCard" => card(node),
        "media" | "mediaInline" => picture(node, at),
        _ if children(node).is_empty() => words(node),
        _ => inline(children(node), at),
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

fn marked(node: &Value, at: At) -> String {
    let text = on_one_line(node["text"].as_str().unwrap_or_default());
    let marks = node["marks"].as_array().map_or(&[][..], Vec::as_slice);
    let has = |name: &str| marks.iter().any(|mark| kind(mark) == name);
    let href = marks.iter().find(|mark| kind(mark) == "link");
    let href = href.and_then(|mark| safe_address(attr(mark, "href")));
    let href = href.filter(|_| !text.trim().is_empty());
    // A line that begins with `[`, has `]:` somewhere and an address behind it defines a link and shows nothing. In code
    // no backslash would help.
    let hides_the_line = href.is_some() && text.contains("]:");
    let mut out = match (has("code") && !at.in_cell && !hides_the_line, &href) {
        (true, _) => code(&text, at),
        (false, Some(_)) => escaped_in_link(&text),
        (false, None) => escaped(&text),
    };
    if text.trim().is_empty() {
        return out;
    }
    for (name, sign) in [("strike", "~~"), ("em", "*"), ("strong", "**")] {
        if has(name) {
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
    match href {
        Some(address) => format!("[{out}](<{address}>)"),
        None => out,
    }
}

/// A code span, or in a cell its words. Nothing for nothing: two backticks alone would open one.
fn code(text: &str, at: At) -> String {
    let text = on_one_line(text);
    if at.in_cell || text.is_empty() {
        return escaped(&text);
    }
    let ticks = "`".repeat(longest_run(&text, '`') + 1);
    let is_at_the_edge = text.starts_with('`') || text.ends_with('`');
    // A reader takes one space off each end, if there is one at both and more than spaces between them.
    let loses_spaces = text.starts_with(' ') && text.ends_with(' ') && !text.trim().is_empty();
    let pad = if is_at_the_edge || loses_spaces {
        " "
    } else {
        ""
    };
    format!("{ticks}{pad}{text}{pad}{ticks}")
}

/// What would be read as Markdown or HTML, as the character it is.
///
/// GitHub's Markdown makes a link of an address somebody typed, and takes everything up to the next space along, the
/// backslash of an escape too: what follows it would count again. So an address stands in `<` and `>` and ends there.
/// What only begins like one gets a backslash in its beginning, whatever comes behind it.
fn escaped(text: &str) -> String {
    escaped_with(text, true)
}

/// The same for the text of a link, which can't hold another one: there an address is no address.
fn escaped_in_link(text: &str) -> String {
    escaped_with(text, false)
}

fn escaped_with(text: &str, can_link: bool) -> String {
    let mut out = String::with_capacity(text.len());
    // Where the text that isn't an address began.
    let (mut from, mut at) = (0, 0);
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        let start = ADDRESS_STARTS.iter().find(|start| starts_with(rest, start));
        let Some(start) = start else {
            at += c.len_utf8();
            continue;
        };
        out.push_str(&signs_escaped(&text[from..at]));
        // Not looked for where there can't be one: each look may read all of the rest.
        let address = can_link.then(|| typed_address(rest, start)).flatten();
        let length = if let Some(address) = address {
            out.push_str(&format!("<{address}>"));
            address.len()
        } else {
            let (before, after) = rest[..start.len()].split_at(sign_at(start));
            out.push_str(&format!("{before}\\{after}"));
            start.len()
        };
        at += length;
        from = at;
    }
    out.push_str(&signs_escaped(&text[from..]));
    out
}

/// What makes an address of the text behind it.
const ADDRESS_STARTS: [&str; 4] = ["https://", "http://", "ftp://", "www."];

/// Where the sign stands that a backslash takes its meaning from.
fn sign_at(start: &str) -> usize {
    start.find([':', '.']).unwrap_or_default()
}

fn signs_escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '~' | '&' | '!'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn starts_with(text: &str, start: &str) -> bool {
    text.get(..start.len())
        .is_some_and(|own| own.eq_ignore_ascii_case(start))
}

/// The address `text` begins with. Its last signs belong to the sentence around it.
fn typed_address<'a>(text: &'a str, start: &str) -> Option<&'a str> {
    // `www.` alone is none between `<` and `>`.
    if !start.ends_with('/') {
        return None;
    }
    // Nothing that ends it for Markdown, and no `|`, which would end a cell.
    let holds = |c: char| c.is_alphanumeric() || "-._~:/?#@!$&'()*+,;=%".contains(c);
    let end = text.find(|c| !holds(c)).unwrap_or(text.len());
    let address = text[..end].trim_end_matches(|c| ".,:;!?'()*_~&".contains(c));
    (address.len() > start.len()).then_some(address)
}

/// Signs that count only at the start of a line: of a heading, a list, a line, or the row under a table's head.
fn at_line_start(text: &str) -> String {
    let lines = text.lines().map(|line| {
        let line = line.trim_start();
        let digits = line.chars().take_while(char::is_ascii_digit).count();
        if line.starts_with(['#', '-', '+', '=', '|', ':']) {
            format!("\\{line}")
        } else if digits > 0 && line[digits..].starts_with(['.', ')']) {
            format!("{}\\{}", &line[..digits], &line[digits..])
        } else {
            line.to_owned()
        }
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn on_one_line(text: &str) -> String {
    clean(text).replace(['\n', '\t'], " ")
}

/// A name or a title inside a text, escaped.
fn label(text: &str) -> String {
    escaped(&short(text))
}

fn short(text: &str) -> String {
    let text = clean(text);
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut short: String = text.chars().take(MOST_LABEL).collect();
    if short.len() < text.len() {
        short.push('…');
    }
    short
}

/// The text of a code block, as it is.
fn raw(node: &Value) -> String {
    let all = children(node).iter().filter_map(|one| one["text"].as_str());
    all.collect()
}

/// Every word in a node, however deep, on one line.
fn words(node: &Value) -> String {
    escaped(&raw_words(node, MOST_WHOLE).0)
}

/// The same as they are, without going down by calls of its own: at most `most` characters, and whether there are more.
fn raw_words(node: &Value, most: usize) -> (String, bool) {
    let (mut words, mut length, mut left) = (String::new(), 0, vec![node]);
    while let Some(node) = left.pop() {
        let attrs = ["text", "title", "alt", "url", "panelType"].map(|name| attr(node, name));
        for text in node["text"].as_str().into_iter().chain(attrs) {
            // Not more of it than fits: one text can be the whole answer.
            let some: String = text.chars().take(most + 1).collect();
            let some = on_one_line(&some);
            let some = some.trim();
            if some.is_empty() {
                continue;
            }
            if length > 0 {
                words.push(' ');
                length += 1;
            }
            let room = most.saturating_sub(length);
            words.extend(some.chars().take(room));
            length += some.chars().count();
            if length > most {
                return (words, true);
            }
        }
        left.extend(children(node).iter().rev());
    }
    (words, false)
}

#[cfg(test)]
mod tests;
