//! Mermaid fences drawn as text, for assistant text.
//!
//! merman-core parses the source and merman-ascii draws it in Unicode; this
//! module decides when to trust the drawing. A diagram that cannot be
//! drawn, or would not fit, is shown as its source with the reason, so the
//! reader never loses what the agent wrote.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt::Display;
use std::panic::{self, AssertUnwindSafe};

use merman_ascii::{
    AsciiOutputOutcome, AsciiRenderOptions, AsciiRenderer, AsciiResourcePolicy,
    AsciiViewportPolicy, OverflowPolicy,
};
use merman_core::{ParseOptions, SemanticParser};
use merman_model::OperationControl;

use crate::text;

mod wrap;

use wrap::wrap_labels;

/// Larger sources stay source: the transcript is rebuilt on every change of
/// the conversation, and a huge diagram would stall each rebuild.
const MAX_SOURCE_BYTES: usize = 20 * 1024;

/// Longest label lengths tried, longest first, on a drawing too wide for
/// the window: the first that fits keeps the most of each label on a line.
const LABEL_LENGTHS: [usize; 6] = [40, 32, 26, 20, 16, 12];

/// Drawings kept by width and source. Cleared when full, which only costs
/// the renders again.
const MEMO_ENTRIES: usize = 64;

/// What a mermaid fence shows.
#[derive(Clone, Debug, PartialEq)]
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

    /// The transcript is rebuilt on every change of the conversation, and
    /// a wide diagram takes up to seven renders to fit: each is drawn once
    /// per width.
    static DRAWN: RefCell<HashMap<(usize, String), Diagram>> = RefCell::new(HashMap::new());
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
    memoized(source, width, || draw_with(source, width, render))
}

/// The diagram drawn earlier for `source` at `width`, or `draw`'s.
fn memoized(source: &str, width: usize, draw: impl FnOnce() -> Diagram) -> Diagram {
    let key = (width, source.to_string());
    if let Some(found) = DRAWN.with(|memo| memo.borrow().get(&key).cloned()) {
        return found;
    }
    let drawn = draw();
    DRAWN.with(|memo| {
        let mut memo = memo.borrow_mut();
        if memo.len() >= MEMO_ENTRIES {
            memo.clear();
        }
        memo.insert(key, drawn.clone());
    });
    drawn
}

/// [`draw`] with the renderer as a parameter, so a failing one can be
/// tested. The renderer answers the drawing or the reason it has none.
/// A drawing wider than `width` is drawn again with its labels wrapped to
/// each of [`LABEL_LENGTHS`] in turn, until one fits.
fn draw_with(
    source: &str,
    width: usize,
    render: impl Fn(&str, usize) -> Result<String, String>,
) -> Diagram {
    if source.len() > MAX_SOURCE_BYTES {
        return Diagram::NotDrawn("too large".to_string());
    }
    let lines = match attempt(source, width, &render) {
        Ok(drawing) => lines_of(&drawing),
        Err(reason) => return Diagram::NotDrawn(reason),
    };
    if lines.is_empty() {
        return Diagram::NotDrawn("empty diagram".to_string());
    }
    let mut narrowest = widest(&lines);
    if narrowest <= width {
        return Diagram::Drawn(lines);
    }
    let mut previous = source.to_string();
    for max in LABEL_LENGTHS {
        let wrapped = wrap_labels(source, max);
        if wrapped == previous {
            continue;
        }
        // A rewrite that does not draw is skipped: the source itself drew,
        // so the note keeps saying it is too wide.
        if let Ok(drawing) = attempt(&wrapped, width, &render) {
            let lines = lines_of(&drawing);
            if !lines.is_empty() {
                let drawn = widest(&lines);
                if drawn <= width {
                    return Diagram::Drawn(lines);
                }
                narrowest = narrowest.min(drawn);
            }
        }
        previous = wrapped;
    }
    Diagram::NotDrawn(too_wide(narrowest, width))
}

/// One render. A renderer bug costs one diagram, not the TUI: this runs
/// inside the draw loop. Asserting unwind safety is sound because nothing
/// the closure borrows is used after a panic.
fn attempt(
    source: &str,
    width: usize,
    render: &impl Fn(&str, usize) -> Result<String, String>,
) -> Result<String, String> {
    let _catching = Catching::start();
    panic::catch_unwind(AssertUnwindSafe(|| render(source, width)))
        .unwrap_or_else(|_| Err("the renderer crashed".to_string()))
}

/// The drawing's lines without trailing blanks or blank lines around them.
/// Their width is measured from these, the way the transcript measures it:
/// the renderer is allowed to overflow.
fn lines_of(drawing: &str) -> Vec<String> {
    let mut lines: Vec<String> = drawing
        .lines()
        .map(|line| line.trim_end().to_string())
        .collect();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let leading = lines.iter().take_while(|line| line.is_empty()).count();
    lines.drain(..leading);
    lines
}

fn widest(lines: &[String]) -> usize {
    lines
        .iter()
        .map(|line| text::width(line))
        .max()
        .unwrap_or(0)
}

fn too_wide(actual: usize, room: usize) -> String {
    format!("wider than the window ({actual} > {room} columns)")
}

/// Draws with merman. The width goes to the viewport, so a compact layout
/// is tried, and overflowing it is allowed: [`draw_with`] measures.
/// Anything but the primary drawing (a structured-text dump, an empty
/// output) is not a diagram.
fn render(source: &str, width: usize) -> Result<String, String> {
    let parser = SemanticParser::new();
    let control = OperationControl::new();
    let context = parser.begin_operation().map_err(first_line)?;
    let parsed = parser
        .parse_diagram_with_options_controlled_in_context_sync(
            source,
            ParseOptions::strict(),
            &control,
            &context,
        )
        .map_err(first_line)?
        .map_err(parse_reason)?
        .ok_or_else(|| "no diagram found".to_string())?;
    let renderer = AsciiRenderer::new(AsciiRenderOptions::unicode()).map_err(first_line)?;
    let viewport = AsciiViewportPolicy::with_max_width(width).overflow(OverflowPolicy::Allow);
    let output = renderer
        .render_parsed_report(
            &parsed,
            viewport,
            &control,
            &context,
            AsciiResourcePolicy::default(),
        )
        .map_err(first_line)?;
    match output.outcome {
        AsciiOutputOutcome::Primary | AsciiOutputOutcome::WideAllowed => Ok(output.text),
        other => Err(format!("no drawing for this diagram ({})", other.as_str())),
    }
}

/// The reason for a source merman cannot parse: its type when it has no
/// renderer, otherwise the error's first line.
fn parse_reason(error: merman_core::Error) -> String {
    match error {
        merman_core::Error::UnsupportedDiagram { diagram_type, .. } => unsupported(&diagram_type),
        merman_core::Error::DetectType(detect) => match detect.text.split_whitespace().next() {
            Some(word) => unsupported(word),
            None => "empty diagram".to_string(),
        },
        other => first_line(other),
    }
}

fn unsupported(kind: &str) -> String {
    format!("unsupported diagram type: {kind}")
}

/// One line for the note above the source.
fn first_line(error: impl Display) -> String {
    let message = error.to_string();
    message
        .lines()
        .next()
        .unwrap_or("unknown error")
        .to_string()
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
            draw("quadrantChart\n  title Reach", 80),
            Diagram::NotDrawn("unsupported diagram type: quadrantChart".to_string())
        );
    }

    #[test]
    fn an_unknown_first_word_is_an_unsupported_type() {
        assert_eq!(
            draw("notADiagram\n  x", 80),
            Diagram::NotDrawn("unsupported diagram type: notADiagram".to_string())
        );
    }

    #[test]
    fn a_blank_source_is_an_empty_diagram() {
        assert_eq!(
            draw("  \n", 80),
            Diagram::NotDrawn("empty diagram".to_string())
        );
    }

    #[test]
    fn a_parse_error_keeps_its_first_line() {
        let Diagram::NotDrawn(reason) = draw("flowchart TD\n  A[unclosed --> B", 80) else {
            panic!("drawn");
        };
        assert!(reason.contains("Unterminated node label"), "{reason}");
        assert!(!reason.contains('\n'));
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
        let untouched = |_: &str, _: usize| -> Result<String, String> {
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
        let crashing = |_: &str, _: usize| -> Result<String, String> {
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
    fn a_diagram_is_drawn_once_per_source_and_width() {
        let renders = Cell::new(0);
        let counted = || {
            renders.set(renders.get() + 1);
            Diagram::NotDrawn("counted".to_string())
        };
        memoized("graph TD\n  memo", 10, counted);
        memoized("graph TD\n  memo", 10, counted);
        memoized("graph TD\n  memo", 11, counted);
        assert_eq!(renders.get(), 2);
    }

    #[test]
    fn blank_lines_around_the_drawing_are_dropped() {
        assert_eq!(
            lines_of("\n  ┌─┐  \n  └─┘\n\n"),
            vec!["  ┌─┐".to_string(), "  └─┘".to_string()]
        );
    }

    /// Draws the source as is, a `<br/>` as a line break: its width is its
    /// longest label line.
    fn echo(source: &str, _: usize) -> Result<String, String> {
        Ok(source.replace("<br/>", "\n"))
    }

    #[test]
    fn the_longest_label_length_that_fits_wins() {
        let source = "graph TD\n  A[aaaa bbbb cccc dddd eeee ffff]";
        assert_eq!(
            draw_with(source, 30, echo),
            Diagram::Drawn(vec![
                "graph TD".to_string(),
                "  A[aaaa bbbb cccc dddd eeee".to_string(),
                "ffff]".to_string(),
            ])
        );
    }

    #[test]
    fn when_no_length_fits_the_narrowest_drawing_is_reported() {
        let source = "graph TD\n  A[aaaa bbbb cccc dddd eeee ffff]";
        assert_eq!(
            draw_with(source, 5, echo),
            Diagram::NotDrawn("wider than the window (13 > 5 columns)".to_string())
        );
    }

    /// SAMPLE A of the plan: four participants, an alt/else block and a
    /// note, about 160 columns wide before its labels are wrapped.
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

    const NOTE: &str = "o guard reverte se o novo morre ou trava antes de ler o record";

    #[test]
    fn sample_a_is_drawn_in_100_columns_by_wrapping_its_labels() {
        let Diagram::Drawn(lines) = draw(SEQUENCE, 100) else {
            panic!("not drawn");
        };
        assert!(widest(&lines) <= 100, "{}", widest(&lines));
        let words: Vec<&str> = lines
            .iter()
            .flat_map(|line| line.split(|c: char| c.is_whitespace() || "│┌┐└┘├┤─".contains(c)))
            .filter(|word| !word.is_empty())
            .collect();
        for expected in ["daemon", "alt", "else"] {
            assert!(words.contains(&expected), "{expected} missing");
        }
        for word in NOTE.split_whitespace() {
            assert!(words.contains(&word), "note word {word} missing");
        }
    }

    #[test]
    fn sample_a_does_not_fit_40_columns() {
        let Diagram::NotDrawn(reason) = draw(SEQUENCE, 40) else {
            panic!("drawn in 40 columns");
        };
        assert!(reason.starts_with("wider than the window ("), "{reason}");
        assert!(reason.ends_with(" > 40 columns)"), "{reason}");
    }

    #[test]
    fn sample_b_is_drawn_in_100_columns() {
        let source = "flowchart TD
  A[Start] --> B{Engine reachable?}
  B -- yes --> C[Open the folder's last conversation]
  B -- no --> D[New conversation + warning]
  C --> E[Render the transcript]
  D --> E";
        let Diagram::Drawn(lines) = draw(source, 100) else {
            panic!("not drawn");
        };
        assert!(widest(&lines) <= 100);
        assert!(
            lines
                .iter()
                .any(|line| line.contains("Open the folder's last conversation"))
        );
    }
}
