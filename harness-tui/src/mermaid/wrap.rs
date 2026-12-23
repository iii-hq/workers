//! Long mermaid labels split at word boundaries with `<br/>`, so a diagram
//! too wide for the window can be drawn narrower.
//!
//! merman-ascii breaks the line at a `<br/>` in participant aliases,
//! messages, notes, node labels and edge labels. Block titles (`alt`,
//! `else`, `loop`…) sit on their frame's top line, where it prints the tag
//! as text, so they stay whole.

use crate::text;

/// What a source draws, as far as wrapping is concerned.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Family {
    Sequence,
    Flowchart,
    Other,
}

/// Flowchart statements that carry no node or edge label.
const FLOWCHART_KEYWORDS: [&str; 9] = [
    "style",
    "classDef",
    "class",
    "click",
    "linkStyle",
    "direction",
    "subgraph",
    "end",
    "accDescr",
];

/// `source` with every label wider than `max` columns split into lines of
/// at most `max` columns where its words allow it. A word wider than `max`
/// stays whole, and existing `<br/>` breaks are kept. Families other than
/// sequence diagrams and flowcharts come back unchanged.
pub fn wrap_labels(source: &str, max: usize) -> String {
    let family = family(source);
    if family == Family::Other {
        return source.to_string();
    }
    let mut out: Vec<String> = Vec::new();
    let mut header_seen = false;
    for line in source.lines() {
        // The header line names the family and has no label.
        if !header_seen && is_header(line) {
            header_seen = true;
            out.push(line.to_string());
            continue;
        }
        out.push(match family {
            Family::Sequence if header_seen => sequence_line(line, max),
            Family::Flowchart if header_seen => flowchart_line(line, max),
            _ => line.to_string(),
        });
    }
    let mut wrapped = out.join("\n");
    if source.ends_with('\n') {
        wrapped.push('\n');
    }
    wrapped
}

/// The family named by the first line that is not front matter, a comment
/// or a directive.
fn family(source: &str) -> Family {
    match header(source).and_then(|line| line.split_whitespace().next()) {
        Some("sequenceDiagram") => Family::Sequence,
        Some("flowchart" | "graph") => Family::Flowchart,
        _ => Family::Other,
    }
}

fn header(source: &str) -> Option<&str> {
    let mut in_front_matter = false;
    for (i, line) in source.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed == "---" && (i == 0 || in_front_matter) {
            in_front_matter = !in_front_matter;
            continue;
        }
        if in_front_matter || trimmed.is_empty() || trimmed.starts_with("%%") {
            continue;
        }
        return Some(trimmed);
    }
    None
}

fn is_header(line: &str) -> bool {
    matches!(
        line.split_whitespace().next(),
        Some("sequenceDiagram" | "flowchart" | "graph")
    )
}

/// A sequence statement with its alias, message or note text wrapped.
fn sequence_line(line: &str, max: usize) -> String {
    let body = line.trim_start();
    let first = body.split_whitespace().next().unwrap_or("");
    let label_start = match first {
        "participant" | "actor" => body.find(" as ").map(|at| at + " as ".len()),
        _ if first.eq_ignore_ascii_case("note") => body.find(':').map(|at| at + 1),
        _ => body
            .find(':')
            .filter(|&at| is_message(&body[..at]))
            .map(|at| at + 1),
    };
    match label_start {
        Some(at) => {
            let indent = &line[..line.len() - body.len()];
            format!("{indent}{}{}", &body[..at], wrap_text(&body[at..], max))
        }
        None => line.to_string(),
    }
}

/// Whether the part before a `:` is `From->>To` with any arrow.
fn is_message(head: &str) -> bool {
    ["->", "-x", "-)"].iter().any(|arrow| head.contains(arrow))
}

/// A flowchart statement with its node and edge labels wrapped.
fn flowchart_line(line: &str, max: usize) -> String {
    let body = line.trim_start();
    let first = body.split_whitespace().next().unwrap_or("");
    if body.starts_with("%%") || FLOWCHART_KEYWORDS.contains(&first) {
        return line.to_string();
    }
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while let Some(&(at, c)) = chars.get(i) {
        let after_id = i > 0 && chars.get(i - 1).is_some_and(|&(_, p)| is_id_char(p));
        if after_id && matches!(c, '[' | '(' | '{' | '>') {
            // A node label: the opening run, the text, then the closing
            // run is copied as ordinary characters.
            let mut open = i + 1;
            while chars
                .get(open)
                .is_some_and(|&(_, o)| matches!(o, '[' | '(' | '{' | '/' | '\\'))
            {
                open += 1;
            }
            let close = label_end(&chars, open);
            let (from, to) = (offset(line, &chars, open), offset(line, &chars, close));
            out.push_str(&line[at..from]);
            out.push_str(&wrap_text(&line[from..to], max));
            i = close;
        } else if c == '|' {
            // An edge label: `-->|text|`.
            let close = (i + 1..chars.len())
                .find(|&k| chars[k].1 == '|')
                .unwrap_or(chars.len());
            let (from, to) = (offset(line, &chars, i + 1), offset(line, &chars, close));
            out.push('|');
            out.push_str(&wrap_text(&line[from..to], max));
            i = close;
            if i < chars.len() {
                out.push('|');
                i += 1;
            }
        } else if let Some(closing) = edge_text_start(&chars, i) {
            // An edge label: `-- text -->`, `-. text .->`, `== text ==>`.
            let from = i + 2;
            let close = (from..chars.len().saturating_sub(1))
                .find(|&k| chars[k].1 == closing[0] && chars[k + 1].1 == closing[1])
                .unwrap_or(chars.len());
            let (start, to) = (offset(line, &chars, from), offset(line, &chars, close));
            out.push_str(&line[at..start]);
            out.push_str(&wrap_text(&line[start..to], max));
            i = close;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

fn is_id_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Byte offset of the `index`-th character, or the line's end.
fn offset(line: &str, chars: &[(usize, char)], index: usize) -> usize {
    chars.get(index).map_or(line.len(), |&(at, _)| at)
}

/// The index of the first closing bracket at or after `from` that is not
/// inside double quotes.
fn label_end(chars: &[(usize, char)], from: usize) -> usize {
    let mut quoted = false;
    for (k, &(_, c)) in chars.iter().enumerate().skip(from) {
        match c {
            '"' => quoted = !quoted,
            ')' | ']' | '}' if !quoted => return k,
            _ => {}
        }
    }
    chars.len()
}

/// When a link with text starts at `i` (`--`, `-.` or `==` right after a
/// node and before a space), the two characters that end its text.
fn edge_text_start(chars: &[(usize, char)], i: usize) -> Option<[char; 2]> {
    let pair = (chars.get(i)?.1, chars.get(i + 1)?.1);
    let closing = match pair {
        ('-', '-') => ['-', '-'],
        ('-', '.') => ['.', '-'],
        ('=', '=') => ['=', '='],
        _ => return None,
    };
    let before = i.checked_sub(1).map(|k| chars[k].1);
    let starts_link = !matches!(before, Some('-' | '=' | '.' | '<'));
    let text_follows = chars.get(i + 2).is_some_and(|&(_, c)| c == ' ');
    (starts_link && text_follows).then_some(closing)
}

/// `text` with each piece between existing `<br/>` breaks wrapped to
/// `max` columns; the whitespace around it is kept.
fn wrap_text(text: &str, max: usize) -> String {
    let core = text.trim();
    if core.is_empty() {
        return text.to_string();
    }
    let start = text.len() - text.trim_start().len();
    let mut out = text[..start].to_string();
    for (piece, separator) in split_breaks(core) {
        out.push_str(&wrap_piece(piece, max));
        out.push_str(separator);
    }
    out.push_str(&text[start + core.len()..]);
    out
}

/// `text` cut at its `<br>`, `<br/>` and `<br />` tags (any case): each
/// piece with the tag that follows it.
fn split_breaks(text: &str) -> Vec<(&str, &str)> {
    // ASCII lowercasing keeps byte offsets, so they index `text` too.
    let lower = text.to_ascii_lowercase();
    let mut parts = Vec::new();
    let (mut piece_start, mut search) = (0, 0);
    while let Some(found) = lower[search..].find("<br") {
        let at = search + found;
        let rest = &lower[at + 3..];
        match rest.find('>') {
            Some(n) if rest[..n].chars().all(|c| c == ' ' || c == '/') => {
                let end = at + 3 + n + 1;
                parts.push((&text[piece_start..at], &text[at..end]));
                piece_start = end;
                search = end;
            }
            _ => search = at + 3,
        }
    }
    parts.push((&text[piece_start..], ""));
    parts
}

/// One piece greedily filled to `max` columns, lines joined by `<br/>`.
fn wrap_piece(piece: &str, max: usize) -> String {
    if text::width(piece) <= max {
        return piece.to_string();
    }
    let mut lines: Vec<String> = Vec::new();
    for word in piece.split_whitespace() {
        match lines.last_mut() {
            Some(line) if text::width(line) + 1 + text::width(word) <= max => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_string()),
        }
    }
    lines.join("<br/>")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sequence(body: &str, max: usize) -> String {
        wrap_labels(&format!("sequenceDiagram\n{body}"), max)
            .trim_start_matches("sequenceDiagram\n")
            .to_string()
    }

    fn flowchart(body: &str, max: usize) -> String {
        wrap_labels(&format!("flowchart TD\n{body}"), max)
            .trim_start_matches("flowchart TD\n")
            .to_string()
    }

    #[test]
    fn a_participant_alias_is_wrapped() {
        assert_eq!(
            sequence("  participant Old as daemon (iii antigo)", 12),
            "  participant Old as daemon (iii<br/>antigo)"
        );
    }

    #[test]
    fn a_message_is_wrapped_after_its_arrow() {
        assert_eq!(
            sequence("  Old->>Old: update::run: salva, baixa, verifica", 20),
            "  Old->>Old: update::run: salva,<br/>baixa, verifica"
        );
        assert_eq!(
            sequence("New-->>App: complete, failed (rolled back)", 20),
            "New-->>App: complete, failed<br/>(rolled back)"
        );
    }

    #[test]
    fn a_note_is_wrapped() {
        assert_eq!(
            sequence("  Note over G,New: o guard reverte se o novo morre", 20),
            "  Note over G,New: o guard reverte se o<br/>novo morre"
        );
    }

    #[test]
    fn block_titles_and_short_labels_stay_whole() {
        let body =
            "  alt workers voltam a ready\n    A->>B: ok\n  else crash, deadline ou stop\n  end";
        assert_eq!(sequence(body, 8), body);
    }

    #[test]
    fn existing_breaks_are_kept_and_each_piece_wrapped() {
        assert_eq!(
            sequence("A->>B: one two<br/>three four five six", 10),
            "A->>B: one two<br/>three four<br/>five six"
        );
        assert_eq!(
            sequence("A->>B: one two<BR>three four five six", 10),
            "A->>B: one two<BR>three four<br/>five six"
        );
    }

    #[test]
    fn a_word_wider_than_the_limit_stays_whole() {
        assert_eq!(
            sequence("A->>B: compose::engine-update now", 8),
            "A->>B: compose::engine-update<br/>now"
        );
    }

    #[test]
    fn node_labels_of_every_shape_are_wrapped() {
        let shapes = [
            ("A[one two three]", "A[one two<br/>three]"),
            ("A(one two three)", "A(one two<br/>three)"),
            ("A{one two three}", "A{one two<br/>three}"),
            ("A((one two three))", "A((one two<br/>three))"),
            ("A>one two three]", "A>one two<br/>three]"),
            ("A([one two three])", "A([one two<br/>three])"),
            ("A[(one two three)]", "A[(one two<br/>three)]"),
            ("A{{one two three}}", "A{{one two<br/>three}}"),
        ];
        for (source, expected) in shapes {
            assert_eq!(flowchart(source, 8), expected, "{source}");
        }
    }

    #[test]
    fn a_quoted_label_keeps_its_quotes_and_brackets() {
        assert_eq!(
            flowchart(r#"  A["call f(x) then [stop]"] --> B"#, 12),
            r#"  A["call f(x)<br/>then [stop]"] --> B"#
        );
    }

    #[test]
    fn edge_labels_are_wrapped() {
        assert_eq!(
            flowchart("  A -->|when it is ready| B", 10),
            "  A -->|when it is<br/>ready| B"
        );
        assert_eq!(
            flowchart("  A -- when it is ready --> B", 10),
            "  A -- when it is<br/>ready --> B"
        );
        assert_eq!(
            flowchart("  A -. when it is ready .-> B", 10),
            "  A -. when it is<br/>ready .-> B"
        );
        assert_eq!(
            flowchart("  A == when it is ready ==> B", 10),
            "  A == when it is<br/>ready ==> B"
        );
    }

    #[test]
    fn links_without_text_and_style_lines_are_unchanged() {
        let body = "  A --> B\n  A --- B\n  A -.-> B\n  A ==> B\n  A --o B\n  style A fill:#f9f,stroke:#333\n  classDef big font-size:20px";
        assert_eq!(flowchart(body, 4), body);
    }

    #[test]
    fn sample_b_is_wrapped_node_by_node() {
        let source = "flowchart TD\n  A[Start] --> B{Engine reachable?}\n  B -- yes --> C[Open the folder's last conversation]\n";
        assert_eq!(
            wrap_labels(source, 16),
            "flowchart TD\n  A[Start] --> B{Engine<br/>reachable?}\n  B -- yes --> C[Open the<br/>folder's last<br/>conversation]\n"
        );
    }

    #[test]
    fn graph_front_matter_and_directives_are_recognised() {
        let source =
            "---\ntitle: a b c d\n---\n%%{init: {'theme':'dark'}}%%\ngraph LR\n  A[one two three]";
        assert_eq!(
            wrap_labels(source, 8),
            "---\ntitle: a b c d\n---\n%%{init: {'theme':'dark'}}%%\ngraph LR\n  A[one two<br/>three]"
        );
    }

    #[test]
    fn other_families_are_unchanged() {
        let source = "classDiagram\n  class A[\"a long label here\"]";
        assert_eq!(wrap_labels(source, 4), source);
    }
}
