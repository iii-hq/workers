//! The trace explorer: recent traces from the engine's memory exporter and
//! the span tree of the selected one, drawn as an indented waterfall.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::text::{self, ago, duration_ms, truncate, wrap, wrap_hard};
use crate::theme;

#[derive(Debug, Clone, Deserialize)]
pub struct TraceSummary {
    pub trace_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub service_name: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub span_count: u64,
    #[serde(default)]
    pub error_count: u64,
    #[serde(default)]
    pub start_time_unix_nano: u64,
    #[serde(default)]
    pub end_time_unix_nano: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SpanEvent {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub attributes: Vec<Value>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SpanNode {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub service_name: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub start_time_unix_nano: u64,
    #[serde(default)]
    pub end_time_unix_nano: u64,
    #[serde(default)]
    pub attributes: Vec<Value>,
    #[serde(default)]
    pub events: Vec<SpanEvent>,
    #[serde(default)]
    pub children: Vec<SpanNode>,
}

fn nanos_to_ms(start: u64, end: u64) -> f64 {
    end.saturating_sub(start) as f64 / 1_000_000.0
}

/// `[[key, value], ...]` attribute lists as pairs.
fn pairs(attributes: &[Value]) -> Vec<(String, String)> {
    attributes
        .iter()
        .filter_map(|pair| {
            let pair = pair.as_array()?;
            let key = pair.first()?.as_str()?.to_string();
            let value = match pair.get(1)? {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            Some((key, value))
        })
        .collect()
}

/// One row of the flattened span tree.
#[derive(Debug, Clone)]
pub struct SpanRow {
    pub depth: usize,
    pub span: SpanNode,
}

/// Rows in depth-first order. Each row keeps its span's own fields; the
/// children move into rows of their own instead of being copied.
fn flatten(nodes: Vec<SpanNode>, depth: usize, out: &mut Vec<SpanRow>) {
    for mut node in nodes {
        let children = std::mem::take(&mut node.children);
        out.push(SpanRow { depth, span: node });
        flatten(children, depth + 1, out);
    }
}

pub enum Action {
    None,
    Reload,
    LoadTree { trace_id: String, generation: u64 },
    Close,
}

#[derive(Debug, Default)]
pub struct TracesState {
    pub list: Vec<TraceSummary>,
    pub list_state: ListState,
    pub loading: bool,
    pub error: Option<String>,
    /// Answers to older requests are dropped.
    pub generation: u64,
    pub filter: String,
    pub editing_filter: bool,
    pub errors_only: bool,
    /// Only traces carrying this `iii.session.id`.
    pub session: Option<String>,
    pub rows: Vec<SpanRow>,
    pub tree_for: Option<String>,
    /// Bumped by every tree request: only the answer carrying the latest
    /// generation applies, a retry of the same trace included.
    pub tree_generation: u64,
    pub tree_loading: bool,
    pub tree_error: Option<String>,
    pub tree_state: ListState,
    pub focus_tree: bool,
    pub detail: bool,
    /// Lines the span details are scrolled down.
    pub detail_scroll: u16,
}

impl TracesState {
    pub fn request(&self) -> Value {
        let mut request = json!({
            "limit": 200,
            "sort_by": "start_time",
            "sort_order": "desc",
        });
        if !self.filter.trim().is_empty() {
            request["name"] = json!(self.filter.trim());
            request["search_all_spans"] = json!(true);
        }
        if self.errors_only {
            request["status"] = json!("error");
        }
        if let Some(session) = &self.session {
            request["attributes"] = json!([["iii.session.id", session]]);
            request["search_all_spans"] = json!(true);
        }
        request
    }

    pub fn set_list(&mut self, list: Vec<TraceSummary>) {
        let keep = self
            .selected()
            .map(|t| t.trace_id.clone())
            .and_then(|id| list.iter().position(|t| t.trace_id == id));
        self.list = list;
        self.loading = false;
        self.error = None;
        self.list_state
            .select(keep.or(if self.list.is_empty() { None } else { Some(0) }));
    }

    pub fn set_tree(&mut self, trace_id: String, roots: Vec<SpanNode>) {
        let mut rows = Vec::new();
        flatten(roots, 0, &mut rows);
        self.rows = rows;
        self.tree_for = Some(trace_id);
        self.tree_loading = false;
        self.tree_error = None;
        self.detail_scroll = 0;
        self.tree_state
            .select(if self.rows.is_empty() { None } else { Some(0) });
    }

    pub fn selected(&self) -> Option<&TraceSummary> {
        self.list_state.selected().and_then(|i| self.list.get(i))
    }

    fn move_selection(state: &mut ListState, len: usize, delta: isize) {
        if len == 0 {
            state.select(None);
            return;
        }
        let current = state.selected().unwrap_or(0) as isize;
        let next = (current + delta).clamp(0, len as isize - 1);
        state.select(Some(next as usize));
    }

    /// Whether the span details are open on the focused tree, where the
    /// movement keys and the wheel scroll them.
    fn detail_open(&self) -> bool {
        self.detail && self.focus_tree
    }

    fn scroll_detail(&mut self, delta: isize) {
        let magnitude = u16::try_from(delta.unsigned_abs()).unwrap_or(u16::MAX);
        self.detail_scroll = if delta < 0 {
            self.detail_scroll.saturating_sub(magnitude)
        } else {
            // The drawing clamps it to the last screenful.
            self.detail_scroll.saturating_add(magnitude)
        };
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Action {
        if self.editing_filter {
            match key.code {
                KeyCode::Enter => {
                    self.editing_filter = false;
                    return Action::Reload;
                }
                KeyCode::Esc => self.editing_filter = false,
                KeyCode::Backspace => {
                    self.filter.pop();
                }
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.filter.push(c);
                }
                _ => {}
            }
            return Action::None;
        }
        let page = 10;
        if self.detail_open() {
            let delta = match key.code {
                KeyCode::Up | KeyCode::Char('k') => Some(-1),
                KeyCode::Down | KeyCode::Char('j') => Some(1),
                KeyCode::PageUp => Some(-page),
                KeyCode::PageDown => Some(page),
                _ => None,
            };
            if let Some(delta) = delta {
                self.scroll_detail(delta);
                return Action::None;
            }
        }
        match key.code {
            KeyCode::Esc if self.detail => self.detail = false,
            KeyCode::Esc if self.focus_tree => self.focus_tree = false,
            KeyCode::Esc | KeyCode::Char('q') => return Action::Close,
            KeyCode::Char('/') => {
                self.editing_filter = true;
            }
            KeyCode::Char('e') => {
                self.errors_only = !self.errors_only;
                return Action::Reload;
            }
            KeyCode::Char('s') => {
                if self.session.is_some() {
                    self.session = None;
                    return Action::Reload;
                }
            }
            KeyCode::Char('r') => return Action::Reload,
            KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') if !self.focus_tree => {
                if !self.rows.is_empty() {
                    self.focus_tree = true;
                }
            }
            KeyCode::BackTab | KeyCode::Left | KeyCode::Char('h') if self.focus_tree => {
                self.focus_tree = false;
                self.detail = false;
            }
            KeyCode::Up | KeyCode::Char('k') => self.step(-1),
            KeyCode::Down | KeyCode::Char('j') => self.step(1),
            KeyCode::Char('G') => self.jump(false),
            KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.step(page / 2)
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.step(-page / 2)
            }
            KeyCode::PageUp => self.step(-page),
            KeyCode::PageDown => self.step(page),
            KeyCode::Enter if self.focus_tree => {
                self.detail = !self.detail;
                self.detail_scroll = 0;
            }
            KeyCode::Enter => {
                if let Some(trace) = self.selected() {
                    let trace_id = trace.trace_id.clone();
                    // Only the answer to this request is applied: a slower
                    // one, for another trace or an earlier try, is dropped.
                    self.tree_generation += 1;
                    self.tree_loading = true;
                    self.tree_error = None;
                    self.focus_tree = true;
                    return Action::LoadTree {
                        trace_id,
                        generation: self.tree_generation,
                    };
                }
            }
            _ => {}
        }
        Action::None
    }

    /// First (`top`) or last row of the focused list.
    pub fn jump(&mut self, top: bool) {
        let (state, len) = if self.focus_tree {
            (&mut self.tree_state, self.rows.len())
        } else {
            (&mut self.list_state, self.list.len())
        };
        if len > 0 {
            state.select(Some(if top { 0 } else { len - 1 }));
        }
        if self.focus_tree {
            self.detail_scroll = 0;
        }
    }

    /// The mouse wheel: scroll the open details, or move the focused list.
    pub fn scroll(&mut self, delta: isize) {
        if self.detail_open() {
            self.scroll_detail(delta);
        } else {
            self.step(delta);
        }
    }

    fn step(&mut self, delta: isize) {
        if self.focus_tree {
            Self::move_selection(&mut self.tree_state, self.rows.len(), delta);
            self.detail_scroll = 0;
        } else {
            Self::move_selection(&mut self.list_state, self.list.len(), delta);
        }
    }
}

pub fn draw(frame: &mut Frame<'_>, area: Rect, state: &mut TracesState, now_ms: u64) {
    let [header, body] = Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).areas(area);
    draw_header(frame, header, state);

    let direction = if body.width >= 110 {
        Direction::Horizontal
    } else {
        Direction::Vertical
    };
    let parts = Layout::default()
        .direction(direction)
        .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
        .split(body);
    draw_list(frame, parts[0], state, now_ms);
    draw_tree(frame, parts[1], state);
}

fn draw_header(frame: &mut Frame<'_>, area: Rect, state: &TracesState) {
    let mut spans = vec![Span::styled(
        " Traces ",
        theme::accent().add_modifier(Modifier::BOLD),
    )];
    let filter = if state.editing_filter {
        format!("filter: {}█", state.filter)
    } else if state.filter.is_empty() {
        "/ filter".to_string()
    } else {
        format!("filter: {}", state.filter)
    };
    spans.push(Span::styled(
        filter,
        if state.editing_filter {
            theme::accent()
        } else {
            theme::muted()
        },
    ));
    spans.push(Span::styled("  ·  ", theme::faint()));
    spans.push(Span::styled(
        if state.errors_only {
            "e: errors only"
        } else {
            "e: all"
        },
        if state.errors_only {
            Style::new().fg(theme::ERROR)
        } else {
            theme::muted()
        },
    ));
    if let Some(session) = &state.session {
        spans.push(Span::styled("  ·  ", theme::faint()));
        spans.push(Span::styled(
            format!("session {} (s clears)", truncate(session, 24)),
            Style::new().fg(theme::INFO),
        ));
    }
    spans.push(Span::styled(
        "  ·  Enter opens  Tab tree  r reloads  q back",
        theme::faint(),
    ));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn status_style(status: &str, errors: u64) -> (char, Style) {
    if errors > 0 || status.eq_ignore_ascii_case("error") {
        ('✖', Style::new().fg(theme::ERROR))
    } else if status.eq_ignore_ascii_case("pending") {
        ('◌', Style::new().fg(theme::WARN))
    } else {
        ('●', Style::new().fg(theme::OK))
    }
}

fn draw_list(frame: &mut Frame<'_>, area: Rect, state: &mut TracesState, now_ms: u64) {
    let focused = !state.focus_tree;
    let title = if state.loading {
        " loading… ".to_string()
    } else {
        format!(" {} traces ", state.list.len())
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme::border(focused))
        .title(title);
    if let Some(error) = &state.error {
        let message = Paragraph::new(error.as_str())
            .style(Style::new().fg(theme::ERROR))
            .wrap(Wrap { trim: true })
            .block(block);
        frame.render_widget(message, area);
        return;
    }
    let inner_width = area.width.saturating_sub(2) as usize;
    let items: Vec<ListItem<'_>> = state
        .list
        .iter()
        .map(|trace| {
            let (glyph, style) = status_style(&trace.status, trace.error_count);
            let when = ago(trace.start_time_unix_nano / 1_000_000, now_ms);
            let took = duration_ms(nanos_to_ms(
                trace.start_time_unix_nano,
                trace.end_time_unix_nano,
            ));
            let fixed = format!("{glyph} {when:>5} {took:>8} ");
            let name_room = inner_width.saturating_sub(text::width(&fixed) + 1);
            let mut name = trace.name.trim_start_matches("execute ").to_string();
            if trace.span_count > 1 {
                name.push_str(&format!(" ·{}", trace.span_count));
            }
            if !trace.service_name.is_empty() {
                name.push_str(&format!("  {}", trace.service_name));
            }
            ListItem::new(Line::from(vec![
                Span::styled(format!("{glyph} "), style),
                Span::styled(format!("{when:>5} {took:>8} "), theme::muted()),
                Span::raw(truncate(&name, name_room)),
            ]))
        })
        .collect();
    let list = List::new(items)
        .block(block)
        .highlight_style(theme::selected().add_modifier(Modifier::BOLD));
    frame.render_stateful_widget(list, area, &mut state.list_state);
}

fn draw_tree(frame: &mut Frame<'_>, area: Rect, state: &mut TracesState) {
    let focused = state.focus_tree;
    let title = match (&state.tree_for, state.tree_loading) {
        (_, true) => " loading spans… ".to_string(),
        (Some(id), false) => format!(" {} · {} spans ", truncate(id, 12), state.rows.len()),
        (None, false) => " spans (Enter on a trace) ".to_string(),
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme::border(focused))
        .title(title);
    if let Some(error) = &state.tree_error {
        frame.render_widget(
            Paragraph::new(error.as_str())
                .style(Style::new().fg(theme::ERROR))
                .wrap(Wrap { trim: true })
                .block(block),
            area,
        );
        return;
    }
    let (tree_area, detail_area) = if state.detail {
        let [top, bottom] =
            Layout::vertical([Constraint::Percentage(45), Constraint::Percentage(55)]).areas(area);
        (top, Some(bottom))
    } else {
        (area, None)
    };

    let start = state
        .rows
        .iter()
        .map(|r| r.span.start_time_unix_nano)
        .min()
        .unwrap_or(0);
    let end = state
        .rows
        .iter()
        .map(|r| r.span.end_time_unix_nano)
        .max()
        .unwrap_or(start);
    let total = end.saturating_sub(start).max(1) as f64;
    let inner = tree_area.width.saturating_sub(2) as usize;
    let bar_width = (inner / 4).clamp(8, 30);
    // glyph (2) + gap (1) + bar + gap and duration (9)
    let label_room = inner.saturating_sub(bar_width + 12);

    let items: Vec<ListItem<'_>> = state
        .rows
        .iter()
        .map(|row| {
            let span = &row.span;
            let (glyph, style) = status_style(&span.status, 0);
            let indent = "  ".repeat(row.depth.min(12));
            let name = span.name.trim_start_matches("execute ");
            let label = truncate(&format!("{indent}{name}"), label_room);
            let pad = label_room.saturating_sub(text::width(&label));
            let offset = ((span.start_time_unix_nano.saturating_sub(start)) as f64 / total
                * bar_width as f64) as usize;
            let length = ((nanos_to_ms(span.start_time_unix_nano, span.end_time_unix_nano)
                * 1_000_000.0
                / total)
                * bar_width as f64)
                .ceil()
                .max(1.0) as usize;
            let offset = offset.min(bar_width - 1);
            let length = length.min(bar_width - offset);
            let took = duration_ms(nanos_to_ms(
                span.start_time_unix_nano,
                span.end_time_unix_nano,
            ));
            ListItem::new(Line::from(vec![
                Span::styled(format!("{glyph} "), style),
                Span::raw(label),
                Span::raw(" ".repeat(pad + 1)),
                Span::raw(" ".repeat(offset)),
                Span::styled("━".repeat(length), style),
                Span::raw(" ".repeat(bar_width - offset - length)),
                Span::styled(format!(" {took:>8}"), theme::muted()),
            ]))
        })
        .collect();
    let list = List::new(items)
        .block(block)
        .highlight_style(theme::selected().add_modifier(Modifier::BOLD));
    frame.render_stateful_widget(list, tree_area, &mut state.tree_state);

    if let Some(detail_area) = detail_area {
        draw_detail(frame, detail_area, state);
    }
}

fn draw_detail(frame: &mut Frame<'_>, area: Rect, state: &mut TracesState) {
    let Some(row) = state.tree_state.selected().and_then(|i| state.rows.get(i)) else {
        return;
    };
    let span = &row.span;
    let width = area.width.saturating_sub(2) as usize;
    let mut lines = vec![
        Line::from(vec![
            Span::styled(span.name.clone(), theme::bold()),
            Span::styled(format!("  {}", span.service_name), theme::muted()),
        ]),
        Line::from(Span::styled(
            format!(
                "status {} · {}",
                if span.status.is_empty() {
                    "unset"
                } else {
                    &span.status
                },
                duration_ms(nanos_to_ms(
                    span.start_time_unix_nano,
                    span.end_time_unix_nano
                ))
            ),
            theme::status(&span.status),
        )),
    ];
    for (key, value) in pairs(&span.attributes) {
        lines.push(Line::from(vec![
            Span::styled(format!("{key} "), theme::muted()),
            Span::raw(truncate(&value, width.saturating_sub(key.len() + 1))),
        ]));
    }
    for event in &span.events {
        let label = match event.name.as_str() {
            "iii.invocation.input" => "input",
            "iii.invocation.output" => "output",
            other => other,
        };
        lines.push(Line::from(Span::styled(
            format!("── {label}"),
            theme::accent(),
        )));
        for (key, value) in pairs(&event.attributes) {
            if key == "iii.payload.json" {
                let pretty = serde_json::from_str::<Value>(&value)
                    .ok()
                    .and_then(|v| serde_json::to_string_pretty(&v).ok())
                    .unwrap_or(value);
                for line in pretty.lines().take(60) {
                    lines.extend(wrap_hard(line, width, Style::new(), &[]));
                }
            } else if !key.starts_with("iii.payload.") {
                lines.extend(wrap(
                    &[(format!("{key} "), theme::muted()), (value, Style::new())],
                    width,
                    &[],
                    &[],
                ));
            }
        }
    }
    // The lines are wrapped here, so their count is what the box shows and
    // the scroll can stop at the last screenful.
    let height = area.height.saturating_sub(2) as usize;
    let max_scroll = u16::try_from(lines.len().saturating_sub(height)).unwrap_or(u16::MAX);
    state.detail_scroll = state.detail_scroll.min(max_scroll);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme::border(true))
        .title(" details · j/k scroll · Enter closes ");
    frame.render_widget(
        Paragraph::new(lines)
            .block(block)
            .scroll((state.detail_scroll, 0)),
        area,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, children: Vec<SpanNode>) -> SpanNode {
        SpanNode {
            name: name.to_string(),
            children,
            ..SpanNode::default()
        }
    }

    #[test]
    fn flatten_lists_spans_depth_first_without_their_subtrees() {
        let roots = vec![node("a", vec![node("b", vec![node("c", vec![])])])];
        let mut rows = Vec::new();
        flatten(roots, 0, &mut rows);
        let shape: Vec<(usize, &str, usize)> = rows
            .iter()
            .map(|r| (r.depth, r.span.name.as_str(), r.span.children.len()))
            .collect();
        assert_eq!(shape, vec![(0, "a", 0), (1, "b", 0), (2, "c", 0)]);
    }

    #[test]
    fn each_tree_request_of_the_same_trace_gets_a_new_generation() {
        let mut state = TracesState::default();
        state.set_list(vec![TraceSummary {
            trace_id: "t".to_string(),
            name: String::new(),
            service_name: String::new(),
            status: String::new(),
            span_count: 0,
            error_count: 0,
            start_time_unix_nano: 0,
            end_time_unix_nano: 0,
        }]);
        let mut generations = Vec::new();
        for _ in 0..2 {
            state.focus_tree = false;
            if let Action::LoadTree { generation, .. } =
                state.on_key(KeyEvent::from(KeyCode::Enter))
            {
                generations.push(generation);
            }
        }
        assert_eq!(generations, vec![1, 2]);
    }

    #[test]
    fn movement_keys_scroll_open_details_instead_of_the_tree() {
        let mut state = TracesState::default();
        state.set_tree("t".to_string(), vec![node("a", vec![]), node("b", vec![])]);
        state.focus_tree = true;
        state.detail = true;
        state.on_key(KeyEvent::from(KeyCode::Char('j')));
        assert_eq!(
            (state.tree_state.selected(), state.detail_scroll),
            (Some(0), 1)
        );
    }
}
