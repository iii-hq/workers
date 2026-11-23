//! Drawing. Everything here reads `App`; the only state it writes is the
//! transcript's line cache and the scroll bookkeeping that depends on the
//! terminal size.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, List, ListItem, ListState, Paragraph, Scrollbar,
    ScrollbarOrientation, ScrollbarState, Wrap,
};
use serde_json::Value;

use crate::app::{App, AskState, Focus, Mode, Popup, Suggest, SuggestKind, View};
use crate::markdown;
use crate::model::{CallStatus, CallView, Item, Tone};
use crate::text::{self, ago, now_ms, one_line, strip_ansi, truncate, wrap, wrap_hard, wrap_plain};
use crate::theme;
use crate::traces;

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const MAX_ARGUMENT_LINES: usize = 40;
const MAX_RESULT_LINES: usize = 80;
const SIDEBAR_MIN_WIDTH: u16 = 90;

/// The transcript laid out for one width, rebuilt only when the entries,
/// the selection/expansion state or the width change.
#[derive(Default)]
pub struct TranscriptCache {
    key: Option<(u64, u64, u16)>,
    lines: Vec<Line<'static>>,
    ranges: Vec<(usize, usize)>,
    /// Visible height, for paging.
    pub page: usize,
    /// The oldest loaded line is on screen: time to load an older page.
    pub at_top: bool,
}

fn spinner(app: &App) -> &'static str {
    SPINNER[app.spinner % SPINNER.len()]
}

pub fn draw(frame: &mut Frame<'_>, app: &mut App) {
    let [header, body, status] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    draw_header(frame, header, app);
    match app.view {
        View::Traces => traces::draw(frame, body, &mut app.traces, now_ms()),
        View::Chat => draw_chat(frame, body, app),
    }
    draw_status(frame, status, app);
    draw_popup(frame, app);
}

// ---------------------------------------------------------------- chrome

fn draw_header(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let mut left = vec![
        Span::styled(" iii ", theme::accent().add_modifier(Modifier::BOLD)),
        Span::styled("harness  ", theme::bold()),
    ];
    match app.view {
        View::Traces => left.push(Span::styled("traces", theme::muted())),
        View::Chat => match app.current_meta() {
            Some(meta) => {
                left.push(Span::raw(truncate(meta.display_title(), 60)));
                if let Some(parent) = meta.parent_id() {
                    left.push(Span::styled(
                        format!(
                            "  ↳ sub-agent of {}",
                            truncate(&app.session_title(parent), 30)
                        ),
                        Style::new().fg(theme::INFO),
                    ));
                }
            }
            None => left.push(Span::styled("new conversation", theme::muted())),
        },
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let cwd = if !home.is_empty() && app.cwd.starts_with(&home) {
        format!("~{}", &app.cwd[home.len()..])
    } else {
        app.cwd.clone()
    };
    let (dot, dot_style) = if app.engine.is_connected() {
        ("●", Style::new().fg(theme::OK))
    } else {
        ("○", Style::new().fg(theme::ERROR))
    };
    let right = vec![
        Span::styled(truncate(&cwd, 40), theme::faint()),
        Span::raw(" "),
        Span::styled(dot, dot_style),
        Span::raw(" "),
    ];
    let right_width: usize = right.iter().map(|s| text::width(&s.content)).sum();
    let [l, r] = Layout::horizontal([Constraint::Min(10), Constraint::Length(right_width as u16)])
        .areas(area);
    frame.render_widget(Paragraph::new(Line::from(left)), l);
    frame.render_widget(Paragraph::new(Line::from(right)), r);
}

fn mode_badge(app: &App) -> Option<Span<'static>> {
    if !app.vim || app.view != View::Chat {
        return None;
    }
    let (label, bg) = match (app.focus, app.mode) {
        (Focus::Composer, Mode::Insert) => (" INSERT ", theme::OK),
        (Focus::Composer, Mode::Normal) => (" NORMAL ", theme::ACCENT),
        (Focus::Transcript, _) => (" TRANSCRIPT ", theme::INFO),
        (Focus::Sidebar, _) => (" LIST ", theme::INFO),
    };
    Some(Span::styled(
        label,
        Style::new()
            .fg(Color::Black)
            .bg(bg)
            .add_modifier(Modifier::BOLD),
    ))
}

fn draw_status(frame: &mut Frame<'_>, area: Rect, app: &App) {
    if let Some(input) = &app.command_line {
        let text = input.text();
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(":", theme::accent()),
                Span::raw(text),
            ])),
            area,
        );
        let (_, (_, column)) = input.layout(area.width.saturating_sub(1) as usize);
        frame.set_cursor_position((area.x + 1 + column as u16, area.y));
        return;
    }
    let mut spans = Vec::new();
    if let Some(badge) = mode_badge(app) {
        spans.push(badge);
    }
    spans.push(Span::raw(" "));
    let meta = app.current_meta();
    match meta {
        Some(m) if m.is_working() => {
            spans.push(Span::styled(
                format!(
                    "{} {}",
                    spinner(app),
                    m.status_reason.as_deref().unwrap_or("working")
                ),
                Style::new().fg(theme::WARN),
            ));
        }
        Some(m) if m.status == "error" => {
            spans.push(Span::styled("✖ error", Style::new().fg(theme::ERROR)));
        }
        _ => spans.push(Span::styled("● ready", Style::new().fg(theme::OK))),
    }
    spans.push(Span::styled("  ·  ", theme::faint()));
    spans.push(Span::styled(app.model_label(), theme::bold()));
    if let Some(effort) = &app.effort {
        spans.push(Span::styled(format!(" · {effort}"), theme::muted()));
    }
    let agent = meta
        .and_then(|m| m.agent_name())
        .map_or_else(|| app.agent.clone(), str::to_string);
    spans.push(Span::styled(format!("  ·  {agent}"), theme::muted()));
    if let Some(context) = app.context.filter(|c| c.usable > 0) {
        let pct = (context.total as f64 / context.usable as f64 * 100.0).round() as u64;
        let style = match pct {
            0..=59 => theme::muted(),
            60..=84 => Style::new().fg(theme::WARN),
            _ => Style::new().fg(theme::ERROR),
        };
        spans.push(Span::styled(
            format!(
                "  ·  ctx {pct}% ({}/{})",
                text::tokens(context.total),
                text::tokens(context.usable)
            ),
            style,
        ));
    } else if let Some(window) = app.context_window() {
        spans.push(Span::styled(
            format!("  ·  window {}", text::tokens(window)),
            theme::faint(),
        ));
    }
    if !app.queued.is_empty() {
        spans.push(Span::styled(
            format!("  ·  queued {}", app.queued.len()),
            Style::new().fg(theme::INFO),
        ));
    }
    if !app.approvals.is_empty() {
        spans.push(Span::styled(
            format!("  ⚠ {} approval(s) :approvals", app.approvals.len()),
            Style::new().fg(theme::WARN).add_modifier(Modifier::BOLD),
        ));
    }
    let mut right = Vec::new();
    if !app.pending.is_empty() {
        right.push(Span::styled(format!("{}  ", app.pending), theme::bold()));
    }
    right.push(match &app.notice {
        Some(notice) => Span::styled(
            format!("{} ", truncate(&one_line(&notice.text), 80)),
            match notice.tone {
                Tone::Error => Style::new().fg(theme::ERROR),
                Tone::Warn => Style::new().fg(theme::WARN),
                Tone::Info => Style::new().fg(theme::INFO),
            },
        ),
        None if app.is_working() => Span::styled("Ctrl-C stops · F1 help ", theme::faint()),
        None => Span::styled("Ctrl-K commands · F1 help ", theme::faint()),
    });
    let right_width: usize = right.iter().map(|s| text::width(&s.content)).sum();
    let [l, r] = Layout::horizontal([Constraint::Min(10), Constraint::Length(right_width as u16)])
        .areas(area);
    frame.render_widget(Paragraph::new(Line::from(spans)), l);
    frame.render_widget(Paragraph::new(Line::from(right)), r);
}

// ------------------------------------------------------------------ chat

fn draw_chat(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let main = if app.show_sidebar && area.width >= SIDEBAR_MIN_WIDTH {
        let sidebar_width = (area.width / 4).clamp(28, 44);
        let [side, main] =
            Layout::horizontal([Constraint::Length(sidebar_width), Constraint::Min(40)])
                .areas(area);
        draw_sidebar(frame, side, app);
        main
    } else {
        area
    };

    let input_width = main.width.saturating_sub(2) as usize;
    let bottom_height = match &app.ask {
        Some(ask) if !ask.typing_other => ask_height(ask, input_width),
        _ => {
            let (lines, _) = app.composer.layout(input_width);
            lines.len().clamp(1, 8) as u16 + 2
        }
    };
    let queue_height = app.queued.len().min(3) as u16;
    let [transcript, queue, bottom] = Layout::vertical([
        Constraint::Min(3),
        Constraint::Length(queue_height),
        Constraint::Length(bottom_height),
    ])
    .areas(main);

    draw_transcript(frame, transcript, app);
    if queue_height > 0 {
        draw_queue(frame, queue, app);
    }
    match &app.ask {
        Some(ask) if !ask.typing_other => draw_ask(frame, bottom, ask),
        _ => draw_composer(frame, bottom, app),
    }
    if let Some(suggest) = &app.suggest {
        draw_suggest(frame, bottom, suggest);
    }
}

fn draw_sidebar(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let focused = app.focus == Focus::Sidebar && app.popup.is_none();
    let sessions = app.sidebar_sessions();
    let now = now_ms();
    let width = area.width.saturating_sub(2) as usize;
    let current_index = sessions
        .iter()
        .position(|s| Some(s.session_id.as_str()) == app.current.as_deref());
    let items: Vec<ListItem<'_>> = sessions
        .iter()
        .map(|session| {
            let (glyph, style) = match session.status.as_str() {
                "working" => (spinner(app), Style::new().fg(theme::WARN)),
                "error" => ("✖", Style::new().fg(theme::ERROR)),
                _ => ("○", theme::faint()),
            };
            let when = ago(session.updated_at, now);
            let room = width.saturating_sub(text::width(&when) + 3);
            let title = truncate(session.display_title(), room);
            let pad = room.saturating_sub(text::width(&title));
            let is_current = Some(session.session_id.as_str()) == app.current.as_deref();
            let title_style = if is_current {
                theme::accent().add_modifier(Modifier::BOLD)
            } else {
                Style::new()
            };
            ListItem::new(Line::from(vec![
                Span::styled(format!("{glyph} "), style),
                Span::styled(title, title_style),
                Span::raw(" ".repeat(pad + 1)),
                Span::styled(when, theme::faint()),
            ]))
        })
        .collect();
    let title = if app.sessions_loaded {
        format!(" Conversations ({}) ", sessions.len())
    } else {
        " Conversations … ".to_string()
    };
    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(theme::border(focused))
                .title(title),
        )
        .highlight_style(theme::selected().add_modifier(Modifier::BOLD));
    let mut state = ListState::default().with_selected(if focused {
        Some(app.sidebar_sel)
    } else {
        current_index
    });
    frame.render_stateful_widget(list, area, &mut state);
}

fn gutter() -> Span<'static> {
    Span::raw("  ")
}

fn user_lines(text: &str, chips: &[String], width: usize, pending: bool) -> Vec<Line<'static>> {
    let bar = Span::styled("▌ ", Style::new().fg(theme::USER));
    let style = if pending {
        theme::muted()
    } else {
        Style::new().add_modifier(Modifier::BOLD)
    };
    let mut lines = wrap_plain(text, width, style, std::slice::from_ref(&bar));
    if !chips.is_empty() {
        lines.push(Line::from(vec![
            bar.clone(),
            Span::styled(format!("⎘ {}", chips.join(" · ")), theme::muted()),
        ]));
    }
    if pending {
        lines.push(Line::from(vec![
            bar,
            Span::styled("sending…", theme::faint()),
        ]));
    }
    lines
}

fn needs_gap(previous: Option<&Item>, item: &Item) -> bool {
    match (previous, item) {
        (None, _) => false,
        (_, Item::User { .. }) | (Some(Item::User { .. }), _) => true,
        (Some(Item::Call(_)), Item::Call(_)) => false,
        (Some(Item::Thinking { .. }), Item::Call(_)) => false,
        _ => true,
    }
}

fn build_lines(app: &App, width: usize) -> (Vec<Line<'static>>, Vec<(usize, usize)>) {
    let mut lines: Vec<Line<'static>> = Vec::new();
    if app.transcript.has_more {
        lines.push(Line::from(Span::styled(
            if app.transcript.loading_older {
                "  ↑ loading earlier messages…"
            } else {
                "  ↑ earlier messages (scroll up or gg)"
            },
            theme::faint(),
        )));
        lines.push(Line::default());
    }
    let selected = if app.focus == Focus::Transcript {
        app.sel_item
    } else {
        None
    };
    let mut ranges = Vec::with_capacity(app.items.len());
    let mut previous: Option<&Item> = None;
    for (i, item) in app.items.iter().enumerate() {
        if needs_gap(previous, item) {
            lines.push(Line::default());
        }
        let start = lines.len();
        let expanded = app.expanded.contains(item.key());
        item_lines(item, expanded, width, &mut lines);
        let end = lines.len();
        if selected == Some(i) {
            for line in &mut lines[start..end] {
                if let Some(first) = line.spans.first_mut() {
                    // Keep the gutter's width so expanded detail stays aligned.
                    let pad = text::width(&first.content).saturating_sub(1);
                    *first = Span::styled(format!("┃{}", " ".repeat(pad)), theme::accent());
                }
                line.style = theme::selected();
            }
        }
        ranges.push((start, end));
        previous = Some(item);
    }
    (lines, ranges)
}

fn item_lines(item: &Item, expanded: bool, width: usize, out: &mut Vec<Line<'static>>) {
    match item {
        Item::User { text, chips, .. } => out.extend(user_lines(text, chips, width, false)),
        Item::Text { text, .. } => out.extend(markdown::render(text, width, &[gutter()])),
        Item::Thinking { text, .. } => {
            let style = theme::muted().add_modifier(Modifier::ITALIC);
            let count = text.lines().count();
            out.push(Line::from(vec![
                gutter(),
                Span::styled(
                    format!(
                        "∴ thinking · {count} line{}{}",
                        if count == 1 { "" } else { "s" },
                        if expanded { "" } else { " (Enter expands)" }
                    ),
                    style,
                ),
            ]));
            if expanded {
                out.extend(wrap_plain(
                    text,
                    width,
                    style,
                    &[gutter(), Span::styled("│ ", theme::faint())],
                ));
            }
        }
        Item::Call(call) => call_lines(call, expanded, width, out),
        Item::Notice { text, tone, .. } => {
            let style = match tone {
                Tone::Info => theme::muted(),
                Tone::Warn => Style::new().fg(theme::WARN),
                Tone::Error => Style::new().fg(theme::ERROR),
            };
            out.extend(wrap(
                &[(format!("◆ {text}"), style)],
                width,
                &[gutter()],
                &[gutter(), Span::raw("  ")],
            ));
        }
    }
}

fn loading_line(prefix: &[Span<'static>; 2]) -> Line<'static> {
    Line::from(vec![
        prefix[0].clone(),
        prefix[1].clone(),
        Span::styled("loading…", theme::faint()),
    ])
}

fn call_lines(call: &CallView, expanded: bool, width: usize, out: &mut Vec<Line<'static>>) {
    let (glyph, style) = match call.status() {
        CallStatus::Running => ("◌", Style::new().fg(theme::WARN)),
        CallStatus::Ok => ("✓", Style::new().fg(theme::OK)),
        CallStatus::Error => ("✗", Style::new().fg(theme::ERROR)),
    };
    let mut spans = vec![gutter(), Span::styled(format!("{glyph} "), style)];
    let id = if call.function_id.is_empty() {
        "(function)".to_string()
    } else {
        call.function_id.clone()
    };
    match &call.description {
        Some(description) => {
            let room = width.saturating_sub(text::width(&id) + 6);
            spans.push(Span::raw(truncate(&one_line(description), room)));
            spans.push(Span::styled(format!("  {id}"), theme::faint()));
        }
        None => spans.push(Span::styled(
            truncate(&id, width.saturating_sub(4)),
            theme::bold(),
        )),
    }
    if call.child_session().is_some() {
        spans.push(Span::styled("  o opens", Style::new().fg(theme::INFO)));
    }
    out.push(Line::from(spans));
    if !expanded {
        return;
    }

    let prefix = [Span::raw("    "), Span::styled("│ ", theme::faint())];
    let header = |label: &str, style: Style| {
        Line::from(vec![
            Span::raw("    "),
            Span::styled(label.to_string(), style),
        ])
    };
    out.push(header("input", theme::accent()));
    if call.elided {
        out.push(loading_line(&prefix));
    } else {
        let pretty = serde_json::to_string_pretty(&call.arguments).unwrap_or_default();
        push_limited(
            out,
            wrap_hard(&pretty, width, Style::new(), &prefix),
            MAX_ARGUMENT_LINES,
        );
    }
    let Some(result) = &call.result else {
        out.push(header("waiting for the result…", theme::faint()));
        return;
    };
    out.push(header(
        if result.is_error { "error" } else { "output" },
        if result.is_error {
            Style::new().fg(theme::ERROR)
        } else {
            theme::accent()
        },
    ));
    if result.elided {
        out.push(loading_line(&prefix));
        return;
    }
    push_limited(
        out,
        result_lines(&result.text, &result.details, width, &prefix),
        MAX_RESULT_LINES,
    );
}

fn push_limited(out: &mut Vec<Line<'static>>, lines: Vec<Line<'static>>, max: usize) {
    let total = lines.len();
    out.extend(lines.into_iter().take(max));
    if total > max {
        out.push(Line::from(vec![
            Span::raw("    "),
            Span::styled(format!("… {} more lines", total - max), theme::faint()),
        ]));
    }
}

/// A result as text: shell output split into its streams, JSON pretty.
fn result_lines(
    text: &str,
    details: &Value,
    width: usize,
    prefix: &[Span<'static>],
) -> Vec<Line<'static>> {
    let parsed: Option<Value> = serde_json::from_str(text)
        .ok()
        .or_else(|| (text.trim().is_empty() && !details.is_null()).then(|| details.clone()));
    if let Some(value) = &parsed {
        if value.get("stdout").is_some() || value.get("stderr").is_some() {
            let mut lines = Vec::new();
            if let Some(code) = value.get("exit_code").and_then(Value::as_i64) {
                let style = if code == 0 {
                    Style::new().fg(theme::OK)
                } else {
                    Style::new().fg(theme::ERROR)
                };
                lines.push(Line::from(
                    [
                        prefix.to_vec(),
                        vec![Span::styled(format!("exit {code}"), style)],
                    ]
                    .concat(),
                ));
            }
            for (stream, style) in [
                ("stdout", Style::new()),
                ("stderr", Style::new().fg(theme::ERROR)),
            ] {
                let body = value.get(stream).and_then(Value::as_str).unwrap_or("");
                if !body.trim().is_empty() {
                    lines.extend(wrap_hard(&strip_ansi(body), width, style, prefix));
                }
            }
            return lines;
        }
        let pretty = serde_json::to_string_pretty(value).unwrap_or_default();
        return wrap_hard(&pretty, width, Style::new(), prefix);
    }
    if text.trim().is_empty() {
        return vec![Line::from(
            [
                prefix.to_vec(),
                vec![Span::styled("(empty)", theme::faint())],
            ]
            .concat(),
        )];
    }
    wrap_hard(&strip_ansi(text), width, Style::new(), prefix)
}

fn welcome(app: &App, width: usize) -> Vec<Line<'static>> {
    let agent = app
        .agents
        .iter()
        .find(|a| a.id == app.agent)
        .map_or_else(|| app.agent.clone(), |a| a.label().to_string());
    let mut lines = vec![
        Line::default(),
        Line::from(vec![
            gutter(),
            Span::styled(
                "New conversation",
                theme::accent().add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::default(),
        Line::from(vec![
            gutter(),
            Span::styled("agent   ", theme::muted()),
            Span::raw(agent),
        ]),
        Line::from(vec![
            gutter(),
            Span::styled("model   ", theme::muted()),
            Span::raw(app.model_label()),
        ]),
        Line::from(vec![
            gutter(),
            Span::styled("folder  ", theme::muted()),
            Span::raw(app.cwd.clone()),
        ]),
        Line::default(),
    ];
    let hint = if app.vim {
        "Describe a task. @ mentions a file and / lists commands and skills. Esc enters NORMAL mode, where : opens the command line (:q quits) and Ctrl-W h/k moves between panes. F1 lists every shortcut."
    } else {
        "Describe a task. @ mentions a file, / lists commands and skills, Ctrl-K opens the palette and F1 lists every shortcut."
    };
    lines.extend(wrap_plain(hint, width, theme::muted(), &[gutter()]));
    lines
}

fn draw_transcript(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let width = area.width.saturating_sub(2) as usize;
    if app.current.is_none() && app.pending_user.is_none() {
        frame.render_widget(Paragraph::new(welcome(app, width)), area);
        app.cache.at_top = false;
        return;
    }
    if !app.transcript.loaded {
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                gutter(),
                Span::styled(
                    format!("{} loading the conversation…", spinner(app)),
                    theme::muted(),
                ),
            ])),
            area,
        );
        return;
    }

    let key = (app.transcript.version, app.view_version, area.width);
    if app.cache.key != Some(key) {
        let (lines, ranges) = build_lines(app, width);
        app.cache.lines = lines;
        app.cache.ranges = ranges;
        app.cache.key = Some(key);
    }

    let mut extra: Vec<Line<'static>> = Vec::new();
    if let Some((_, text)) = &app.pending_user {
        extra.push(Line::default());
        extra.extend(user_lines(text, &[], width, true));
    }
    if app.is_working() {
        let reason = app
            .current_meta()
            .and_then(|m| m.status_reason.clone())
            .unwrap_or_else(|| "working".to_string());
        extra.push(Line::default());
        extra.push(Line::from(vec![
            gutter(),
            Span::styled(
                format!("{} {reason}…  (Ctrl-C stops)", spinner(app)),
                Style::new().fg(theme::WARN),
            ),
        ]));
    }

    let cached = app.cache.lines.len();
    let total = cached + extra.len();
    let height = area.height as usize;
    app.cache.page = height.saturating_sub(2).max(1);
    let max_scroll = total.saturating_sub(height);
    if app.reveal_selection {
        if let Some(&(start, end)) = app.sel_item.and_then(|i| app.cache.ranges.get(i)) {
            let top = max_scroll.saturating_sub(app.scroll.min(max_scroll));
            if start < top {
                app.scroll = max_scroll.saturating_sub(start);
            } else if end > top + height {
                let new_top = end.saturating_sub(height).min(start);
                app.scroll = max_scroll.saturating_sub(new_top);
            }
        }
        app.reveal_selection = false;
    }
    app.scroll = app.scroll.min(max_scroll);
    let top = max_scroll - app.scroll;
    app.cache.at_top = top == 0;

    let visible: Vec<Line<'static>> = (top..(top + height).min(total))
        .map(|i| {
            if i < cached {
                app.cache.lines[i].clone()
            } else {
                extra[i - cached].clone()
            }
        })
        .collect();
    frame.render_widget(Paragraph::new(visible), area);
    if total > height {
        let mut state = ScrollbarState::new(max_scroll).position(top);
        frame.render_stateful_widget(
            Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None)
                .track_symbol(Some(" "))
                .thumb_style(theme::faint()),
            area,
            &mut state,
        );
    }
}

fn draw_queue(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let width = area.width as usize;
    let lines: Vec<Line<'_>> = app
        .queued
        .iter()
        .take(3)
        .map(|q| {
            Line::from(vec![
                Span::styled(" ⏳ queued  ", Style::new().fg(theme::INFO)),
                Span::styled(
                    truncate(&one_line(&q.text()), width.saturating_sub(12)),
                    theme::muted(),
                ),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
}

fn composer_title(app: &App) -> String {
    if let Some(ask) = app.ask.as_ref().filter(|a| a.typing_other) {
        return format!(
            " Answer to “{}” · Enter answers · Esc back to the options ",
            ask.question().map_or("", |q| q.header.as_str())
        );
    }
    let send = if app.is_working() { "queues" } else { "sends" };
    match (app.vim, app.mode) {
        (false, _) => format!(" Message · Enter {send} · Alt-Enter new line · Esc stops "),
        (true, Mode::Insert) => {
            format!(" Message · Enter {send} · Alt-Enter new line · Esc NORMAL ")
        }
        (true, Mode::Normal) => {
            format!(" Message · i insert · Enter {send} · : commands · Ctrl-W k transcript ")
        }
    }
}

fn draw_composer(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let focused = app.focus == Focus::Composer
        && app.popup.is_none()
        && app.command_line.is_none()
        && app.view == View::Chat;
    let border = match (focused, app.mode) {
        (true, Mode::Normal) if app.vim => Style::new().fg(theme::ACCENT),
        (true, _) => Style::new().fg(theme::OK),
        (false, _) => theme::faint(),
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(border)
        .title(Span::styled(composer_title(app), border));
    let inner = block.inner(area);
    let (lines, (row, column)) = app.composer.layout(inner.width as usize);
    let height = inner.height.max(1) as usize;
    let first = row.saturating_sub(height - 1);
    let text: Vec<Line<'_>> = if app.composer.is_empty() {
        let hint = if app.vim && app.mode == Mode::Normal {
            "NORMAL — i to type, : for commands"
        } else {
            "Type a message — @ file, / commands"
        };
        vec![Line::from(Span::styled(hint, theme::faint()))]
    } else {
        lines
            .into_iter()
            .skip(first)
            .take(height)
            .map(Line::from)
            .collect()
    };
    frame.render_widget(Paragraph::new(text).block(block), area);
    if focused {
        frame.set_cursor_position((inner.x + column as u16, inner.y + (row - first) as u16));
    }
}

fn ask_height(ask: &AskState, width: usize) -> u16 {
    let Some(question) = ask.question() else {
        return 3;
    };
    let question_lines = wrap_plain(&question.question, width, Style::new(), &[]).len();
    // question, blank, options, "Other", blank, hint, two borders
    (question_lines + question.options.len() + 1 + 3 + 2) as u16
}

fn draw_ask(frame: &mut Frame<'_>, area: Rect, ask: &AskState) {
    let Some(question) = ask.question() else {
        return;
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(theme::border(true))
        .title(Span::styled(
            format!(
                " Question {}/{} · {} ",
                ask.index + 1,
                ask.questions.len(),
                question.header
            ),
            theme::accent().add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(area);
    let width = inner.width as usize;
    let mut lines = wrap_plain(&question.question, width, theme::bold(), &[]);
    lines.push(Line::default());
    for (i, option) in question.options.iter().enumerate() {
        let cursor = if i == ask.sel { "› " } else { "  " };
        let mark = if question.multi_select {
            if ask.checked.get(i).copied().unwrap_or(false) {
                "[x] ".to_string()
            } else {
                "[ ] ".to_string()
            }
        } else {
            format!("{}. ", i + 1)
        };
        let style = if i == ask.sel {
            theme::accent().add_modifier(Modifier::BOLD)
        } else {
            Style::new()
        };
        let mut spans = vec![
            Span::styled(cursor, theme::accent()),
            Span::styled(format!("{mark}{}", option.label), style),
        ];
        if let Some(description) = &option.description {
            let used: usize = spans.iter().map(|s| text::width(&s.content)).sum();
            spans.push(Span::styled(
                truncate(&format!(" — {description}"), width.saturating_sub(used)),
                theme::muted(),
            ));
        }
        lines.push(Line::from(spans));
    }
    let other = question.options.len();
    lines.push(Line::from(vec![
        Span::styled(if ask.sel == other { "› " } else { "  " }, theme::accent()),
        Span::styled(
            "Other — type the answer",
            if ask.sel == other {
                theme::accent().add_modifier(Modifier::BOLD)
            } else {
                theme::muted()
            },
        ),
    ]));
    lines.push(Line::default());
    lines.push(Line::from(Span::styled(
        if question.multi_select {
            "j/k chooses · Space marks · Enter confirms · Esc dismisses"
        } else {
            "j/k or 1-9 chooses · Enter confirms · type to answer freely · Esc dismisses"
        },
        theme::faint(),
    )));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn draw_suggest(frame: &mut Frame<'_>, anchor: Rect, suggest: &Suggest) {
    let rows = suggest.items.len().clamp(1, 8) as u16;
    let width = anchor.width.min(80);
    let height = rows + 2;
    let area = Rect {
        x: anchor.x,
        y: anchor.y.saturating_sub(height),
        width,
        height,
    };
    frame.render_widget(Clear, area);
    let title = match suggest.kind {
        SuggestKind::Slash => " commands · Tab accepts · Ctrl-N/P ",
        SuggestKind::File => " files · Tab accepts · Ctrl-N/P ",
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(theme::border(true))
        .title(title);
    if suggest.items.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled("searching…", theme::faint())).block(block),
            area,
        );
        return;
    }
    let inner_width = width.saturating_sub(2) as usize;
    let items: Vec<ListItem<'_>> = suggest
        .items
        .iter()
        .map(|item| {
            let label = truncate(&item.label, inner_width);
            let room = inner_width.saturating_sub(text::width(&label) + 2);
            ListItem::new(Line::from(vec![
                Span::raw(label),
                Span::styled(
                    format!("  {}", truncate(&item.detail, room)),
                    theme::muted(),
                ),
            ]))
        })
        .collect();
    let mut state = ListState::default().with_selected(Some(suggest.sel));
    frame.render_stateful_widget(
        List::new(items)
            .block(block)
            .highlight_style(theme::selected().add_modifier(Modifier::BOLD)),
        area,
        &mut state,
    );
}

// ---------------------------------------------------------------- popups

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width.saturating_sub(2));
    let height = height.min(area.height.saturating_sub(2));
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 3,
        width,
        height,
    }
}

fn popup_block(title: &str) -> Block<'_> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(theme::border(true))
        .title(Span::styled(
            format!(" {title} "),
            theme::accent().add_modifier(Modifier::BOLD),
        ))
}

type HelpSection = (&'static str, &'static [(&'static str, &'static str)]);

const HELP_LEFT: &[HelpSection] = &[
    (
        "Everywhere",
        &[
            (":", "command line (:q :new :model :e <id> :compact)"),
            ("Ctrl-K", "command palette"),
            ("Ctrl-N  Ctrl-P", "new conversation · switch model"),
            ("Ctrl-G  Ctrl-T", "sub-agents · traces"),
            ("Ctrl-W h j k l", "move between panes (Ctrl-W o: list)"),
            ("Tab", "next pane"),
            ("Ctrl-C", "clear the field · stop the turn · twice: quit"),
            ("PgUp PgDn", "scroll the transcript"),
        ],
    ),
    (
        "Message · INSERT",
        &[
            ("Enter", "send (queued while a turn runs)"),
            ("Alt-Enter Ctrl-J", "new line"),
            ("Esc", "NORMAL mode"),
            ("@  /", "mention a file · commands and skills"),
            ("Ctrl-W Ctrl-U", "delete a word · to the line start"),
        ],
    ),
    (
        "Message · NORMAL",
        &[
            ("i a I A o O", "insert"),
            ("h l w b e 0 ^ $", "move in the line"),
            ("j k gg G", "move lines (j/k at the edge: sent history)"),
            ("x X D C s S", "delete · change"),
            ("d c y + motion", "dd cc yy dw cw y$ … with counts"),
            ("p P  u Ctrl-R", "paste · undo · redo"),
            ("r ~ J", "replace · toggle case · join lines"),
            ("Enter", "send"),
        ],
    ),
];

const HELP_RIGHT: &[HelpSection] = &[
    (
        "Transcript",
        &[
            ("j k  { }", "blocks · previous/next message"),
            ("gg G", "first · last"),
            ("Ctrl-D Ctrl-U", "half page (Ctrl-F Ctrl-B page)"),
            ("Enter za l h", "toggle · open · close a call or thought"),
            ("zR zM", "expand · collapse everything"),
            ("o gd", "open the sub-agent of a harness::spawn"),
            ("t", "traces of this conversation"),
            ("i Esc", "back to the message"),
        ],
    ),
    (
        "Conversations",
        &[
            ("j k gg G", "move"),
            ("Enter l", "open"),
            ("o n", "new"),
            ("r cw  dd", "rename · delete"),
        ],
    ),
    (
        "Traces",
        &[
            ("j k gg G", "move"),
            ("/ e", "filter by name · errors only"),
            ("Enter", "open the trace · span details"),
            ("h l Tab", "list · span tree"),
            ("r q", "reload · back"),
        ],
    ),
];

fn help_lines(sections: &[HelpSection]) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for (section, keys) in sections {
        lines.push(Line::from(Span::styled(
            *section,
            theme::accent().add_modifier(Modifier::BOLD),
        )));
        for (key, what) in *keys {
            lines.push(Line::from(vec![
                Span::styled(format!("  {key:<17}"), theme::bold()),
                Span::raw(*what),
            ]));
        }
        lines.push(Line::default());
    }
    lines
}

fn draw_popup(frame: &mut Frame<'_>, app: &App) {
    let Some(popup) = &app.popup else {
        return;
    };
    let screen = frame.area();
    match popup {
        Popup::Help => {
            let left = help_lines(HELP_LEFT);
            let right = help_lines(HELP_RIGHT);
            let height = left.len().max(right.len()) as u16 + 2;
            let area = centered(screen, 132, height);
            frame.render_widget(Clear, area);
            let block = popup_block("Shortcuts · any key closes");
            let inner = block.inner(area);
            frame.render_widget(block, area);
            let [l, r] =
                Layout::horizontal([Constraint::Percentage(52), Constraint::Percentage(48)])
                    .areas(inner);
            frame.render_widget(Paragraph::new(left), l);
            frame.render_widget(Paragraph::new(right), r);
        }
        Popup::Picker(picker) => {
            let filtered = picker.filtered();
            let height = (filtered.len() as u16 + 4).clamp(6, 24);
            let area = centered(screen, 84, height);
            frame.render_widget(Clear, area);
            let block = popup_block(&picker.title);
            let inner = block.inner(area);
            frame.render_widget(block, area);
            let [query, list] =
                Layout::vertical([Constraint::Length(2), Constraint::Min(1)]).areas(inner);
            frame.render_widget(
                Paragraph::new(vec![
                    Line::from(vec![
                        Span::styled("› ", theme::accent()),
                        Span::raw(picker.query.clone()),
                        Span::styled("█", theme::faint()),
                    ]),
                    Line::from(Span::styled(
                        "type to filter · ↑↓ or Ctrl-J/K · Enter chooses · Esc closes",
                        theme::faint(),
                    )),
                ]),
                query,
            );
            let width = list.width as usize;
            let items: Vec<ListItem<'_>> = filtered
                .iter()
                .filter_map(|&i| picker.items.get(i))
                .map(|item| {
                    let label = truncate(&item.label, width.saturating_sub(4));
                    let room = width.saturating_sub(text::width(&label) + 3);
                    ListItem::new(Line::from(vec![
                        Span::raw(label),
                        Span::styled(
                            format!("  {}", truncate(&item.detail, room)),
                            theme::muted(),
                        ),
                    ]))
                })
                .collect();
            let mut state = ListState::default().with_selected(Some(picker.sel));
            frame.render_stateful_widget(
                List::new(items).highlight_style(theme::selected().add_modifier(Modifier::BOLD)),
                list,
                &mut state,
            );
        }
        Popup::Approvals { sel } => {
            let area = centered(screen, 90, 20);
            frame.render_widget(Clear, area);
            let width = area.width.saturating_sub(4) as usize;
            let mut lines = Vec::new();
            for (i, approval) in app.approvals.iter().enumerate() {
                let style = if i == *sel {
                    theme::accent().add_modifier(Modifier::BOLD)
                } else {
                    Style::new()
                };
                lines.push(Line::from(vec![
                    Span::styled(if i == *sel { "› " } else { "  " }, theme::accent()),
                    Span::styled(approval.function_id.clone(), style),
                    Span::styled(
                        format!(
                            "  {}",
                            truncate(&app.session_title(&approval.session_id), 40)
                        ),
                        theme::muted(),
                    ),
                ]));
                if i == *sel {
                    let pretty =
                        serde_json::to_string_pretty(&approval.arguments).unwrap_or_default();
                    lines.extend(
                        wrap_hard(&pretty, width, theme::muted(), &[Span::raw("    ")])
                            .into_iter()
                            .take(10),
                    );
                }
            }
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                "y/Enter approves · n denies · j/k chooses · Esc closes",
                theme::faint(),
            )));
            frame.render_widget(
                Paragraph::new(lines)
                    .block(popup_block("Pending approvals"))
                    .wrap(Wrap { trim: false }),
                area,
            );
        }
        Popup::Confirm { message, .. } => {
            let area = centered(screen, 64, 6);
            frame.render_widget(Clear, area);
            frame.render_widget(
                Paragraph::new(vec![
                    Line::from(message.clone()),
                    Line::default(),
                    Line::from(vec![
                        Span::styled("[y] ", theme::accent()),
                        Span::raw("yes   "),
                        Span::styled("[n] ", theme::accent()),
                        Span::raw("no"),
                    ]),
                ])
                .wrap(Wrap { trim: false })
                .block(popup_block("Confirm")),
                area,
            );
        }
        Popup::Rename { input, .. } => {
            let area = centered(screen, 64, 5);
            frame.render_widget(Clear, area);
            let block = popup_block("Rename conversation · Enter saves · Esc cancels");
            let inner = block.inner(area);
            let (lines, (row, column)) = input.layout(inner.width as usize);
            let text: Vec<Line<'_>> = lines.into_iter().take(1).map(Line::from).collect();
            frame.render_widget(Paragraph::new(text).block(block), area);
            if row == 0 {
                frame.set_cursor_position((inner.x + column as u16, inner.y));
            }
        }
    }
}
