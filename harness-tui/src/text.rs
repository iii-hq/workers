//! Width-aware text layout: greedy word wrap over styled runs, hard wrap
//! for preformatted output, and the small formatting helpers views share.

use std::time::{SystemTime, UNIX_EPOCH};

use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub fn width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

pub fn spans_width(spans: &[Span<'_>]) -> usize {
    spans.iter().map(|s| width(&s.content)).sum()
}

/// Split off the longest head of `s` that fits in `room` columns, always at
/// least one character so callers make progress.
fn split_at_width(s: &str, room: usize) -> (&str, &str) {
    let mut used = 0;
    for (i, ch) in s.char_indices() {
        let w = ch.width().unwrap_or(0);
        if used + w > room && i > 0 {
            return s.split_at(i);
        }
        used += w;
    }
    (s, "")
}

/// Words and whitespace runs of one line, in order.
fn pieces(s: &str) -> impl Iterator<Item = (&str, bool)> {
    let mut rest = s;
    std::iter::from_fn(move || {
        let first = rest.chars().next()?;
        let space = first.is_whitespace();
        let end = rest
            .char_indices()
            .find(|(_, c)| c.is_whitespace() != space)
            .map_or(rest.len(), |(i, _)| i);
        let (piece, tail) = rest.split_at(end);
        rest = tail;
        Some((piece, space))
    })
}

struct Filler<'p> {
    width: usize,
    rest: &'p [Span<'static>],
    out: Vec<Line<'static>>,
    line: Vec<Span<'static>>,
    used: usize,
    start: usize,
    /// A space folded out of the text, written only if a piece follows on
    /// the same line.
    pending_space: Option<Style>,
}

impl Filler<'_> {
    fn break_line(&mut self) {
        self.out.push(Line::from(std::mem::take(&mut self.line)));
        self.line = self.rest.to_vec();
        self.used = spans_width(self.rest);
        self.start = self.used;
        self.pending_space = None;
    }

    /// Place one unbreakable piece: on this line when it fits, else on the
    /// next, cut at the edge only when it is longer than a whole line.
    fn place(&mut self, piece: &str, style: Style) {
        // Estimated once and decremented by each emitted head's width, so a
        // long piece costs one pass; the final piece is measured before it
        // is placed (see below).
        let mut piece_width = width(piece);
        let gap = usize::from(self.pending_space.is_some());
        if self.used + gap + piece_width > self.width && self.used > self.start {
            self.break_line();
        } else if let Some(space_style) = self.pending_space {
            self.line.push(Span::styled(" ", space_style));
            self.used += 1;
        }
        self.pending_space = None;
        let mut rest = piece;
        loop {
            if rest.is_empty() {
                return;
            }
            while self.used + piece_width > self.width {
                let room = self.width.saturating_sub(self.used).max(1);
                let (head, tail) = split_at_width(rest, room);
                piece_width = piece_width.saturating_sub(width(head));
                self.line.push(Span::styled(head.to_string(), style));
                self.break_line();
                rest = tail;
                if rest.is_empty() {
                    return;
                }
            }
            // A cut can split a sequence measured as one (a ligature, an
            // emoji with a modifier), so the estimate may be short of the
            // tail's real width: measure it once, and keep cutting when it
            // does not fit after all.
            let real = width(rest);
            if self.used + real <= self.width {
                self.line.push(Span::styled(rest.to_string(), style));
                self.used += real;
                return;
            }
            piece_width = real;
        }
    }
}

/// Word-wrap styled runs into lines of at most `width` columns. `first`
/// prefixes the first line and `rest` every continuation line; a `\n` inside
/// a run starts a new line.
pub fn wrap(
    runs: &[(String, Style)],
    max_width: usize,
    first: &[Span<'static>],
    rest: &[Span<'static>],
) -> Vec<Line<'static>> {
    fill(
        runs.iter()
            .map(|(text, style)| (text.as_str(), *style, false)),
        max_width,
        first,
        rest,
    )
}

/// [`wrap`] with a literal flag per run. Prose folds whitespace runs into
/// one space and breaks between words; a literal run (inline code) keeps its
/// whitespace as written and stays one piece.
pub fn wrap_runs(
    runs: &[(String, Style, bool)],
    max_width: usize,
    first: &[Span<'static>],
    rest: &[Span<'static>],
) -> Vec<Line<'static>> {
    fill(
        runs.iter()
            .map(|(text, style, literal)| (text.as_str(), *style, *literal)),
        max_width,
        first,
        rest,
    )
}

fn fill<'r>(
    runs: impl Iterator<Item = (&'r str, Style, bool)>,
    max_width: usize,
    first: &[Span<'static>],
    rest: &[Span<'static>],
) -> Vec<Line<'static>> {
    let mut f = Filler {
        width: max_width.max(8),
        rest,
        out: Vec::new(),
        line: first.to_vec(),
        used: spans_width(first),
        start: spans_width(first),
        pending_space: None,
    };
    for (text, style, literal) in runs {
        for (i, segment) in text.split('\n').enumerate() {
            if i > 0 {
                f.break_line();
            }
            if literal {
                if !segment.is_empty() {
                    f.place(segment, style);
                }
                continue;
            }
            for (piece, is_space) in pieces(segment) {
                if is_space {
                    if f.used > f.start {
                        f.pending_space = Some(style);
                    }
                    continue;
                }
                f.place(piece, style);
            }
        }
    }
    f.out.push(Line::from(f.line));
    f.out
}

/// Plain text, word-wrapped, with one style and one prefix for every line.
pub fn wrap_plain(
    text: &str,
    width: usize,
    style: Style,
    prefix: &[Span<'static>],
) -> Vec<Line<'static>> {
    fill(std::iter::once((text, style, false)), width, prefix, prefix)
}

/// Preformatted text: every source line kept, long ones cut at the edge.
pub fn wrap_hard(
    text: &str,
    width: usize,
    style: Style,
    prefix: &[Span<'static>],
) -> Vec<Line<'static>> {
    let room = width.saturating_sub(spans_width(prefix)).max(4);
    let mut out = Vec::new();
    for raw in text.lines() {
        let expanded = raw.replace('\t', "    ");
        let mut rest = expanded.as_str();
        loop {
            let (head, tail) = split_at_width(rest, room);
            let mut line = prefix.to_vec();
            line.push(Span::styled(head.to_string(), style));
            out.push(Line::from(line));
            rest = tail;
            if rest.is_empty() {
                break;
            }
        }
    }
    if out.is_empty() {
        out.push(Line::from(prefix.to_vec()));
    }
    out
}

/// Cut to at most `max` columns, the ellipsis included, when something was
/// dropped. A wide character that does not fit before the ellipsis goes.
pub fn truncate(s: &str, max: usize) -> String {
    if width(s) <= max {
        return s.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let room = max - 1;
    let mut used = 0;
    let mut end = 0;
    for (i, ch) in s.char_indices() {
        let w = ch.width().unwrap_or(0);
        if used + w > room {
            break;
        }
        used += w;
        end = i + ch.len_utf8();
    }
    format!("{}…", &s[..end])
}

/// Whitespace runs (newlines included) collapsed to single spaces.
pub fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Drop terminal escape sequences from captured program output.
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            Some('[') => {
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                chars.next();
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {
                chars.next();
            }
        }
    }
    out
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// How long ago an epoch-milliseconds instant was, in a few characters.
pub fn ago(then_ms: u64, now_ms: u64) -> String {
    let secs = now_ms.saturating_sub(then_ms) / 1000;
    match secs {
        0..=9 => "now".to_string(),
        10..=59 => format!("{secs}s"),
        60..=3599 => format!("{}min", secs / 60),
        3600..=86_399 => format!("{}h", secs / 3600),
        _ => format!("{}d", secs / 86_400),
    }
}

/// A duration in milliseconds, compact.
pub fn duration_ms(ms: f64) -> String {
    if ms < 1.0 {
        format!("{:.0}µs", ms * 1000.0)
    } else if ms < 1000.0 {
        format!("{ms:.1}ms")
    } else if ms < 60_000.0 {
        format!("{:.2}s", ms / 1000.0)
    } else {
        format!("{:.1}min", ms / 60_000.0)
    }
}

/// A token count, compact: 812, 12.4k, 1.2M.
pub fn tokens(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1000..=999_999 => format!("{:.1}k", n as f64 / 1000.0),
        _ => format!("{:.1}M", n as f64 / 1_000_000.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(lines: &[Line<'_>]) -> Vec<String> {
        lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect()
    }

    #[test]
    fn wrap_breaks_between_words_and_keeps_the_continuation_prefix() {
        let lines = wrap(
            &[("alpha beta gamma delta".to_string(), Style::new())],
            12,
            &[Span::raw("- ")],
            &[Span::raw("  ")],
        );
        assert_eq!(plain(&lines), vec!["- alpha beta", "  gamma", "  delta"]);
    }

    #[test]
    fn wrap_cuts_a_word_longer_than_the_line() {
        let lines = wrap(&[("abcdefghijkl".to_string(), Style::new())], 8, &[], &[]);
        assert_eq!(plain(&lines), vec!["abcdefgh", "ijkl"]);
    }

    #[test]
    fn strip_ansi_removes_color_codes() {
        assert_eq!(strip_ansi("\u{1b}[32mok\u{1b}[0m done"), "ok done");
    }

    #[test]
    fn truncate_marks_the_cut() {
        assert_eq!(truncate("harness-tui", 6), "harne…");
    }

    #[test]
    fn truncate_keeps_wide_characters_and_the_ellipsis_inside_the_width() {
        assert_eq!(
            (truncate("界面", 2).as_str(), truncate("界面", 3).as_str()),
            ("…", "界…")
        );
    }

    #[test]
    fn a_literal_run_keeps_its_spaces() {
        let lines = wrap_runs(
            &[
                ("run ".to_string(), Style::new(), false),
                ("a  b".to_string(), Style::new(), true),
                ("  now".to_string(), Style::new(), false),
            ],
            40,
            &[],
            &[],
        );
        assert_eq!(plain(&lines), vec!["run a  b now"]);
    }
}
