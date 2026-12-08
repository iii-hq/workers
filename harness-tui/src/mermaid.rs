//! Mermaid fences drawn as text, for assistant text.
//!
//! The drawing comes from `mermaid-text`; this module decides when to trust
//! it. A diagram that cannot be drawn, or would not fit, is shown as its
//! source with the reason, so the reader never loses what the agent wrote.

use std::cell::Cell;
use std::panic::{self, AssertUnwindSafe};

use mermaid_text::{Error, RenderOptions};

use crate::text;

/// Larger sources stay source: the transcript is rebuilt on every change of
/// the conversation, and a huge diagram would stall each rebuild.
const MAX_SOURCE_BYTES: usize = 20 * 1024;

/// What a mermaid fence shows.
#[derive(Debug, PartialEq)]
pub enum Diagram {
    /// The drawing, one entry per line, without trailing blanks.
    Drawn(Vec<String>),
    /// Why the source is shown instead.
    NotDrawn(String),
}

thread_local! {
    /// Set while a renderer runs under `catch_unwind`, so the panic hook
    /// leaves the terminal in the UI for a panic that is caught.
    static CATCHING: Cell<bool> = const { Cell::new(false) };
}

/// Whether a panic on this thread is about to be caught by [`draw`]: the
/// panic hook then neither restores the terminal nor prints over the UI.
pub fn panic_is_caught() -> bool {
    CATCHING.with(Cell::get)
}

/// Clears [`CATCHING`] on drop, so an unwinding renderer clears it too.
struct Catching;

impl Catching {
    fn start() -> Self {
        CATCHING.with(|flag| flag.set(true));
        Self
    }
}

impl Drop for Catching {
    fn drop(&mut self) {
        CATCHING.with(|flag| flag.set(false));
    }
}

/// Whether a fence's info string names a mermaid block. Only its first word
/// counts, as in other Markdown renderers (```` ```mermaid title=x ````).
pub fn is_mermaid(info: &str) -> bool {
    info.split_whitespace().next() == Some("mermaid")
}

/// Draws `source` within `width` columns, or says why it is not drawn.
pub fn draw(source: &str, width: usize) -> Diagram {
    draw_with(source, width, |source, width| {
        let options = RenderOptions {
            max_width: Some(width),
            ..RenderOptions::default()
        };
        mermaid_text::render_with_options(source, &options)
    })
}

/// [`draw`] with the renderer as a parameter, so a failing one can be tested.
fn draw_with(
    source: &str,
    width: usize,
    render: impl Fn(&str, usize) -> Result<String, Error>,
) -> Diagram {
    if source.len() > MAX_SOURCE_BYTES {
        return Diagram::NotDrawn("too large".to_string());
    }
    // A renderer bug costs one diagram, not the TUI: this runs inside the
    // draw loop. Asserting unwind safety is sound because nothing the
    // closure borrows is used after a panic.
    let rendered = {
        let _catching = Catching::start();
        panic::catch_unwind(AssertUnwindSafe(|| render(source, width)))
    };
    match rendered {
        Ok(Ok(drawing)) => fit(&drawing, width),
        Ok(Err(error)) => Diagram::NotDrawn(reason(&error)),
        Err(_) => Diagram::NotDrawn("the renderer crashed".to_string()),
    }
}

/// The drawing's lines when they fit `width`. The width is measured here,
/// the way the transcript measures it, because the renderer's budget is
/// only a hint for some diagram types (sequence diagrams ignore it).
fn fit(drawing: &str, width: usize) -> Diagram {
    let mut lines: Vec<String> = drawing
        .lines()
        .map(|line| line.trim_end().to_string())
        .collect();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let leading = lines.iter().take_while(|line| line.is_empty()).count();
    lines.drain(..leading);
    if lines.is_empty() {
        return Diagram::NotDrawn("empty diagram".to_string());
    }
    let widest = lines
        .iter()
        .map(|line| text::width(line))
        .max()
        .unwrap_or(0);
    if widest > width {
        return Diagram::NotDrawn(too_wide(widest, width));
    }
    Diagram::Drawn(lines)
}

fn too_wide(actual: usize, room: usize) -> String {
    format!("wider than the window ({actual} > {room} columns)")
}

/// One line for the note above the source.
fn reason(error: &Error) -> String {
    match error {
        Error::EmptyInput => "empty diagram".to_string(),
        Error::UnsupportedDiagram(kind) => format!("unsupported diagram type: {kind}"),
        Error::ParseError(message) => message.lines().next().unwrap_or("parse error").to_string(),
        Error::TooWide { requested, actual } => too_wide(*actual, *requested),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_first_word_of_the_info_string_counts() {
        assert!(is_mermaid("mermaid"));
        assert!(is_mermaid("mermaid title=flow"));
        assert!(!is_mermaid("mermaidx"));
        assert!(!is_mermaid("rust mermaid"));
        assert!(!is_mermaid(""));
    }

    #[test]
    fn a_flowchart_is_drawn_within_the_width() {
        let Diagram::Drawn(lines) = draw("flowchart LR\n  A[Início] --> B[Fim]", 60) else {
            panic!("not drawn");
        };
        assert!(lines.iter().any(|line| line.contains("Início")));
        assert!(lines.iter().all(|line| text::width(line) <= 60));
    }

    #[test]
    fn an_unsupported_type_names_itself() {
        assert_eq!(
            draw("kanban\n  Todo", 80),
            Diagram::NotDrawn("unsupported diagram type: kanban".to_string())
        );
    }

    #[test]
    fn a_drawing_wider_than_the_room_is_not_drawn() {
        let wide = |_: &str, _: usize| Ok("┌".repeat(12));
        assert_eq!(
            draw_with("graph TD", 10, wide),
            Diagram::NotDrawn("wider than the window (12 > 10 columns)".to_string())
        );
    }

    #[test]
    fn a_source_over_the_limit_is_not_rendered() {
        let huge = format!("graph TD\n{}", "%% filler\n".repeat(MAX_SOURCE_BYTES / 10));
        let untouched = |_: &str, _: usize| -> Result<String, Error> {
            panic!("the renderer ran");
        };
        assert_eq!(
            draw_with(&huge, 80, untouched),
            Diagram::NotDrawn("too large".to_string())
        );
    }

    #[test]
    fn a_panicking_renderer_falls_back_and_is_flagged_while_it_runs() {
        let flagged = Cell::new(false);
        let crashing = |_: &str, _: usize| -> Result<String, Error> {
            flagged.set(panic_is_caught());
            panic!("renderer bug");
        };
        assert_eq!(
            draw_with("graph TD", 80, crashing),
            Diagram::NotDrawn("the renderer crashed".to_string())
        );
        assert!(flagged.get());
        assert!(!panic_is_caught());
    }

    #[test]
    fn a_parse_error_keeps_its_first_line() {
        let error = Error::ParseError("line 2: unexpected `]`\n  at A]".to_string());
        assert_eq!(reason(&error), "line 2: unexpected `]`");
    }

    #[test]
    fn blank_lines_around_the_drawing_are_dropped() {
        assert_eq!(
            fit("\n  ┌─┐  \n  └─┘\n\n", 10),
            Diagram::Drawn(vec!["  ┌─┐".to_string(), "  └─┘".to_string()])
        );
    }
}
