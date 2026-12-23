//! Markdown to styled, wrapped terminal lines, for assistant text.
//!
//! Variants that carry data are matched with `{ .. }`, so a pulldown-cmark
//! minor that adds a field still compiles.

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::mermaid::{self, Diagram};
use crate::text::{self, spans_width, wrap_hard, wrap_plain, wrap_runs};
use crate::theme;

pub fn render(src: &str, width: usize, indent: &[Span<'static>]) -> Vec<Line<'static>> {
    let mut renderer = Renderer {
        width,
        indent: indent.to_vec(),
        ..Renderer::default()
    };
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for (event, range) in Parser::new_ext(src, options).into_offset_iter() {
        if let Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) = &event {
            // A fence still streaming shows its source: half a diagram
            // would flicker between partial drawings and parse errors.
            renderer.diagram =
                mermaid::is_mermaid(info) && src.get(range).is_some_and(fence_closed);
        }
        renderer.event(event);
    }
    renderer.finish()
}

/// Whether a fenced block, from its opening fence to its end, ends with a
/// closing fence. pulldown-cmark ends an unclosed fence where the text
/// ends, which is where a streaming reply stops for now.
fn fence_closed(block: &str) -> bool {
    // Lines inside a quote or a list item carry its `>` and indent.
    fn strip(line: &str) -> &str {
        line.trim_start_matches(|c: char| c == '>' || c.is_whitespace())
            .trim_end()
    }
    let mut lines = block.trim_end().lines();
    let Some(open) = lines.next().map(strip) else {
        return false;
    };
    let Some(mark) = open.chars().next().filter(|c| matches!(c, '`' | '~')) else {
        return false;
    };
    let size = open.chars().take_while(|c| *c == mark).count();
    lines
        .last()
        .map(strip)
        .is_some_and(|close| close.len() >= size && close.chars().all(|c| c == mark))
}

#[derive(Default)]
struct Table {
    rows: Vec<Vec<String>>,
    cell: String,
    header_rows: usize,
}

#[derive(Default)]
struct Renderer {
    width: usize,
    indent: Vec<Span<'static>>,
    out: Vec<Line<'static>>,
    /// Text, style, and whether it is literal (inline code keeps its
    /// whitespace).
    runs: Vec<(String, Style, bool)>,
    styles: Vec<Style>,
    /// One entry per open list: the next number of an ordered one.
    lists: Vec<Option<u64>>,
    /// The bullet or number the next flushed line starts with.
    marker: Option<String>,
    quote: usize,
    code: Option<String>,
    /// The open code block is a closed mermaid fence: drawn, not listed.
    diagram: bool,
    table: Option<Table>,
    /// A block ended: the next one is separated by a blank line.
    gap: bool,
}

impl Renderer {
    fn style(&self) -> Style {
        self.styles.last().copied().unwrap_or_default()
    }

    fn push_style(&mut self, f: impl FnOnce(Style) -> Style) {
        let style = f(self.style());
        self.styles.push(style);
    }

    fn quote_prefix(&self) -> Vec<Span<'static>> {
        let mut prefix = self.indent.clone();
        for _ in 0..self.quote {
            prefix.push(Span::styled("│ ", theme::faint()));
        }
        prefix
    }

    fn base(&self) -> Vec<Span<'static>> {
        let mut base = self.quote_prefix();
        if self.lists.len() > 1 {
            base.push(Span::raw("  ".repeat(self.lists.len() - 1)));
        }
        base
    }

    fn open_block(&mut self) {
        if self.gap && !self.out.is_empty() && self.lists.is_empty() {
            self.out.push(Line::from(self.quote_prefix()));
        }
        self.gap = false;
    }

    /// An item whose first block is not text (`1. - child`, `1. ```…`) has
    /// no line of its own yet: its marker gets one, or the block would
    /// drop it. Taken, so it is never printed twice.
    fn emit_pending_marker(&mut self) {
        if let Some(marker) = self.marker.take() {
            let mut line = self.base();
            line.push(Span::styled(marker.trim_end().to_string(), theme::accent()));
            self.out.push(Line::from(line));
        }
    }

    fn flush(&mut self) {
        if self.runs.is_empty() {
            return;
        }
        let runs = std::mem::take(&mut self.runs);
        let base = self.base();
        let (first, rest) = match self.marker.take() {
            Some(marker) => {
                let mut first = base.clone();
                first.push(Span::styled(marker.clone(), theme::accent()));
                let mut rest = base;
                rest.push(Span::raw(" ".repeat(text::width(&marker))));
                (first, rest)
            }
            None if !self.lists.is_empty() => {
                let mut inner = base;
                inner.push(Span::raw("  "));
                (inner.clone(), inner)
            }
            None => (base.clone(), base),
        };
        self.out.extend(wrap_runs(&runs, self.width, &first, &rest));
    }

    fn event(&mut self, event: Event<'_>) {
        if self.table.is_some() {
            self.table_event(event);
            return;
        }
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(t) => match self.code.as_mut() {
                Some(buffer) => buffer.push_str(&t),
                None => {
                    let style = self.style();
                    self.runs.push((t.to_string(), style, false));
                }
            },
            Event::Code(t) => self.runs.push((t.to_string(), theme::code(), true)),
            Event::SoftBreak => {
                let style = self.style();
                self.runs.push((" ".to_string(), style, false));
            }
            Event::HardBreak => {
                let style = self.style();
                self.runs.push(("\n".to_string(), style, false));
            }
            Event::Rule => {
                self.flush();
                self.open_block();
                let mut line = self.quote_prefix();
                let room = self.width.saturating_sub(text::width(
                    &line.iter().map(|s| s.content.as_ref()).collect::<String>(),
                ));
                line.push(Span::styled("─".repeat(room.min(60)), theme::faint()));
                self.out.push(Line::from(line));
                self.gap = true;
            }
            Event::TaskListMarker(done) => {
                let style = self.style();
                let mark = if done { "☑ " } else { "☐ " };
                self.runs.push((mark.to_string(), style, false));
            }
            Event::Html(t) | Event::InlineHtml(t) => {
                self.runs.push((t.to_string(), theme::muted(), false));
            }
            Event::FootnoteReference(t) => {
                self.runs.push((format!("[{t}]"), theme::muted(), false));
            }
            _ => {}
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph { .. } => self.open_block(),
            Tag::Heading { .. } => {
                self.flush();
                self.open_block();
                self.push_style(|s| s.patch(theme::accent()).add_modifier(Modifier::BOLD));
            }
            Tag::BlockQuote { .. } => {
                self.flush();
                self.open_block();
                self.quote += 1;
            }
            Tag::CodeBlock { .. } => {
                self.flush();
                self.emit_pending_marker();
                self.open_block();
                self.code = Some(String::new());
            }
            Tag::List(start) => {
                self.flush();
                self.emit_pending_marker();
                if self.lists.is_empty() {
                    self.open_block();
                }
                self.lists.push(start);
            }
            Tag::Item { .. } => {
                self.flush();
                let marker = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        let marker = format!("{n}. ");
                        *n += 1;
                        marker
                    }
                    _ => "• ".to_string(),
                };
                self.marker = Some(marker);
            }
            Tag::Emphasis { .. } => self.push_style(|s| s.add_modifier(Modifier::ITALIC)),
            Tag::Strong { .. } => self.push_style(|s| s.add_modifier(Modifier::BOLD)),
            Tag::Strikethrough { .. } => {
                self.push_style(|s| s.add_modifier(Modifier::CROSSED_OUT));
            }
            Tag::Link { .. } => {
                self.push_style(|s| s.fg(theme::INFO).add_modifier(Modifier::UNDERLINED));
            }
            Tag::Image { .. } => {
                self.runs
                    .push(("[image] ".to_string(), theme::muted(), false));
                self.push_style(|s| s.patch(theme::muted()));
            }
            Tag::Table { .. } => {
                self.flush();
                self.open_block();
                self.table = Some(Table::default());
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                self.flush();
                self.gap = true;
            }
            TagEnd::Heading { .. } => {
                self.flush();
                self.styles.pop();
                self.gap = true;
            }
            TagEnd::BlockQuote { .. } => {
                self.flush();
                self.quote = self.quote.saturating_sub(1);
                self.gap = true;
            }
            TagEnd::CodeBlock => {
                if let Some(code) = self.code.take() {
                    if std::mem::take(&mut self.diagram) {
                        self.emit_diagram(&code);
                    } else {
                        self.emit_code(&code);
                    }
                }
                self.gap = true;
            }
            TagEnd::List { .. } => {
                self.flush();
                self.lists.pop();
                if self.lists.is_empty() {
                    self.gap = true;
                }
            }
            TagEnd::Item => {
                self.flush();
                self.marker = None;
            }
            TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Link
            | TagEnd::Image => {
                self.styles.pop();
            }
            _ => {}
        }
    }

    /// Where a code block's lines start: the block's indent, and the
    /// item's when the block sits in a list.
    fn code_indent(&self) -> Vec<Span<'static>> {
        let mut indent = self.base();
        if !self.lists.is_empty() {
            indent.push(Span::raw("  "));
        }
        indent
    }

    /// A closed mermaid fence: the drawing, in the code block's gutter and
    /// colours, or the source as any code block under one faint line
    /// saying why it is not drawn.
    fn emit_diagram(&mut self, source: &str) {
        let indent = self.code_indent();
        let mut prefix = indent.clone();
        prefix.push(Span::styled(" ", theme::code()));
        let room = self.width.saturating_sub(spans_width(&prefix));
        match mermaid::draw(source, room) {
            Diagram::Drawn(lines) => {
                self.out.extend(lines.into_iter().map(|line| {
                    let mut spans = prefix.clone();
                    spans.push(Span::styled(line, theme::code()));
                    Line::from(spans)
                }));
            }
            Diagram::NotDrawn(reason) => {
                let mut note = indent;
                note.push(Span::raw(" "));
                let room = self.width.saturating_sub(spans_width(&note));
                let text = text::truncate(&format!("mermaid · not drawn: {reason}"), room);
                note.push(Span::styled(text, theme::faint()));
                self.out.push(Line::from(note));
                self.emit_code(source);
            }
        }
    }

    fn emit_code(&mut self, code: &str) {
        let mut prefix = self.code_indent();
        prefix.push(Span::styled(" ", theme::code()));
        let lines = wrap_hard(
            code.trim_end_matches('\n'),
            self.width,
            theme::code(),
            &prefix,
        );
        self.out.extend(lines);
    }

    fn table_event(&mut self, event: Event<'_>) {
        let Some(table) = self.table.as_mut() else {
            return;
        };
        match event {
            Event::Start(Tag::TableHead { .. } | Tag::TableRow { .. }) => {
                table.rows.push(Vec::new())
            }
            Event::End(TagEnd::TableHead) => table.header_rows = table.rows.len(),
            Event::Start(Tag::TableCell { .. }) => table.cell.clear(),
            Event::End(TagEnd::TableCell) => {
                let cell = std::mem::take(&mut table.cell);
                if let Some(row) = table.rows.last_mut() {
                    row.push(cell);
                }
            }
            Event::Text(t) | Event::Code(t) => table.cell.push_str(&t),
            Event::End(TagEnd::Table) => {
                if let Some(table) = self.table.take() {
                    self.render_table(&table);
                }
            }
            _ => {}
        }
    }

    fn render_table(&mut self, table: &Table) {
        let cols = table.rows.iter().map(Vec::len).max().unwrap_or(0);
        if cols == 0 {
            return;
        }
        let mut widths = vec![0; cols];
        for row in &table.rows {
            for (i, cell) in row.iter().enumerate() {
                widths[i] = widths[i].max(text::width(cell.trim()));
            }
        }
        let base = self.base();
        let base_width: usize = base.iter().map(|s| text::width(&s.content)).sum();
        let total = widths.iter().sum::<usize>() + 3 * (cols - 1);
        let header = theme::bold();
        if base_width + total > self.width {
            for (r, row) in table.rows.iter().enumerate() {
                let style = if r < table.header_rows {
                    header
                } else {
                    Style::new()
                };
                let joined = row.iter().map(|c| c.trim()).collect::<Vec<_>>().join(" │ ");
                self.out
                    .extend(wrap_plain(&joined, self.width, style, &base));
            }
            self.gap = true;
            return;
        }
        for (r, row) in table.rows.iter().enumerate() {
            let style = if r < table.header_rows {
                header
            } else {
                Style::new()
            };
            let mut spans = base.clone();
            for (i, width) in widths.iter().enumerate() {
                if i > 0 {
                    spans.push(Span::styled(" │ ", theme::faint()));
                }
                let cell = row.get(i).map_or("", |c| c.trim());
                let pad = width.saturating_sub(text::width(cell));
                spans.push(Span::styled(format!("{cell}{}", " ".repeat(pad)), style));
            }
            self.out.push(Line::from(spans));
            if r + 1 == table.header_rows {
                let rule = widths
                    .iter()
                    .map(|w| "─".repeat(*w))
                    .collect::<Vec<_>>()
                    .join("─┼─");
                let mut line = base.clone();
                line.push(Span::styled(rule, theme::faint()));
                self.out.push(Line::from(line));
            }
        }
        self.gap = true;
    }

    fn finish(mut self) -> Vec<Line<'static>> {
        self.flush();
        if let Some(code) = self.code.take() {
            self.emit_code(&code);
        }
        while self
            .out
            .last()
            .is_some_and(|l| l.spans.iter().all(|s| s.content.trim().is_empty()))
        {
            self.out.pop();
        }
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(src: &str, width: usize) -> Vec<String> {
        render(src, width, &[])
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect()
    }

    #[test]
    fn lists_get_markers_and_paragraphs_get_a_gap() {
        let lines = plain("Intro\n\n- one\n- two\n\n1. first\n2. second", 40);
        assert_eq!(
            lines,
            vec!["Intro", "", "• one", "• two", "", "1. first", "2. second"]
        );
    }

    #[test]
    fn code_blocks_keep_their_lines() {
        let lines = plain("```rust\nfn main() {}\nlet x = 1;\n```", 40);
        assert_eq!(lines, vec![" fn main() {}", " let x = 1;"]);
    }

    #[test]
    fn inline_code_keeps_its_spaces() {
        assert_eq!(plain("run `a  b` now", 40), vec!["run a  b now"]);
    }

    #[test]
    fn a_list_inside_an_item_keeps_both_markers() {
        assert_eq!(plain("1. - child", 40), vec!["1.", "  • child"]);
    }

    #[test]
    fn a_code_block_opening_an_item_keeps_the_marker_once() {
        assert_eq!(
            plain("1. ```\n   code\n   ```\n2. two", 40),
            vec!["1.", "   code", "2. two"]
        );
    }

    #[test]
    fn tables_align_their_columns() {
        let lines = plain("| a | bb |\n|---|---|\n| ccc | d |", 40);
        assert_eq!(lines, vec!["a   │ bb", "────┼───", "ccc │ d "]);
    }

    /// A sequence diagram with Portuguese labels, an alt/else block and a
    /// note, drawn about 190 columns wide.
    const SEQUENCE: &str = "sequenceDiagram
  participant App as app iii
  participant Old as daemon (iii antigo)
  participant G as guard (iii.old)
  participant New as iii novo (mesmo pid)
  App->>Old: compose::engine-update
  Old->>Old: update::run: salva, baixa, verifica, prepara workers
  Old->>G: start_guard (setsid)
  Old->>New: swap_and_exec: install + execv
  New->>New: trial::on_startup: conta tentativa
  alt workers voltam a ready
    New->>New: verify, complete
    New-->>App: complete, succeeded
  else crash, deadline ou stop
    New->>Old: roll_back_and_exec: restaura e exec do antigo
    Old-->>App: complete, failed (rolled back)
  end
  Note over G,New: o guard reverte se o novo morre ou trava antes de ler o record";

    fn fenced(info: &str, body: &str) -> String {
        format!("```{info}\n{body}\n```")
    }

    /// The source as an ordinary code block draws it.
    fn as_code(body: &str) -> Vec<String> {
        body.lines().map(|line| format!(" {line}")).collect()
    }

    #[test]
    fn a_mermaid_fence_is_drawn_within_the_width() {
        let lines = plain(&fenced("mermaid", SEQUENCE), 200);
        for label in [
            "app iii",
            "daemon (iii antigo)",
            "guard (iii.old)",
            "iii novo (mesmo pid)",
        ] {
            assert!(lines.iter().any(|l| l.contains(label)), "{label} missing");
        }
        assert!(lines.iter().any(|l| l.contains('┌') && l.contains('─')));
        assert!(lines.iter().all(|l| text::width(l) <= 200));
        assert!(!lines.iter().any(|l| l.contains("not drawn")));
    }

    #[test]
    fn a_diagram_too_wide_even_wrapped_shows_its_source_under_a_note() {
        let lines = plain(&fenced("mermaid", SEQUENCE), 40);
        // The note is cut to the width; mermaid.rs tests its full text.
        assert!(
            lines[0].starts_with(" mermaid · not drawn: wider than"),
            "{}",
            lines[0]
        );
        assert!(text::width(&lines[0]) <= 40);
        // The source is drawn as any code block of that width.
        assert_eq!(lines[1..], plain(&fenced("", SEQUENCE), 40)[..]);
    }

    #[test]
    fn an_unsupported_diagram_type_shows_its_source_under_a_note() {
        let body = "quadrantChart\n  title Reach";
        let mut expected =
            vec![" mermaid · not drawn: unsupported diagram type: quadrantChart".to_string()];
        expected.extend(as_code(body));
        assert_eq!(plain(&fenced("mermaid", body), 80), expected);
    }

    #[test]
    fn a_plain_code_block_with_mermaid_source_is_unchanged() {
        let body = "sequenceDiagram\n  A->>B: hi";
        assert_eq!(plain(&fenced("", body), 80), as_code(body));
        assert_eq!(plain(&fenced("text", body), 80), as_code(body));
    }

    #[test]
    fn a_mermaid_fence_still_streaming_shows_its_source() {
        let body = "flowchart LR\n  A --> B";
        assert_eq!(plain(&format!("```mermaid\n{body}"), 80), as_code(body));
    }

    #[test]
    fn a_mermaid_fence_in_a_list_item_is_drawn_under_its_marker() {
        let lines = plain(
            "1. ```mermaid\n   flowchart LR\n   A[Início] --> B[Fim]\n   ```",
            80,
        );
        assert_eq!(lines[0], "1.");
        assert!(lines[1..].iter().all(|l| l.starts_with("   ")));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("Início") && l.contains('│'))
        );
    }

    #[test]
    fn a_fence_is_closed_by_a_fence_at_least_as_long() {
        assert!(fence_closed("```mermaid\ngraph TD\n```"));
        assert!(fence_closed("~~~mermaid\ngraph TD\n~~~~\n"));
        assert!(fence_closed("```mermaid\n> graph TD\n> ```"));
        assert!(!fence_closed("```mermaid\ngraph TD"));
        assert!(!fence_closed("````mermaid\ngraph TD\n```"));
        assert!(!fence_closed("```mermaid\ngraph TD\n``"));
        assert!(!fence_closed("```mermaid"));
    }
}
