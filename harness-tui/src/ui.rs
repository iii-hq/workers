//! Drawing, in the "Focus" layout: one column for the conversation, the
//! rest on demand (sessions, sub-agents, traces), a status line and a hint
//! line at the bottom. Everything here reads `App`; the only state it
//! writes is the transcript's line cache and the scroll bookkeeping.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crossterm::style::Colored;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, List, ListItem, ListState, Paragraph, Scrollbar,
    ScrollbarOrientation, ScrollbarState, Wrap,
};
use serde_json::Value;

use crate::app::connect::{Dialog as ConnectDialog, Status as ModelStatus};
use crate::app::{
    App, ApprovalKey, AskState, ComposerOwner, Decision, Focus, Mode, Popup, Suggest, SuggestKind,
    View, approval_key, card_choices,
};
use crate::markdown;
use crate::model::{Approval, CallStatus, CallView, Item, Tone};
use crate::present::{self, DiffKind, Kind};
use crate::text::{self, ago, now_ms, one_line, strip_ansi, truncate, wrap, wrap_hard, wrap_plain};
use crate::theme;
use crate::traces;

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const COLLAPSED_DIFF_LINES: usize = 5;
const COLLAPSED_OUTPUT_LINES: usize = 3;
const MAX_DETAIL_LINES: usize = 80;
const SIDEBAR_MIN_WIDTH: u16 = 90;
/// Argument lines the approval card shows before pointing at :approvals.
const APPROVAL_ARGUMENT_LINES: usize = 4;
/// Rows under its label an ask option's description may fill; the rest ends in `…`.
const ASK_DESCRIPTION_ROWS: usize = 3;

/// A one-shot highlight starts on the first frame that shows its destination.
#[derive(Default)]
pub(crate) enum Highlight {
    #[default]
    Off,
    Pending,
    Playing(Instant),
}

impl Highlight {
    const DURATION: Duration = Duration::from_millis(840);

    fn elapsed(&mut self) -> Option<Duration> {
        if matches!(self, Self::Pending) {
            *self = Self::Playing(Instant::now());
        }
        if let Self::Playing(start) = self {
            let elapsed = start.elapsed();
            if elapsed < Self::DURATION {
                return Some(elapsed);
            }
            *self = Self::Off;
        }
        None
    }

    pub(crate) fn playing(&self) -> bool {
        matches!(self, Self::Playing(start) if start.elapsed() < Self::DURATION)
    }
}

/// The transcript laid out for one width, rebuilt only when the entries,
/// the selection/expansion state or the width change.
#[derive(Default)]
pub struct TranscriptCache {
    key: Option<(u64, u64, u16)>,
    lines: Vec<Line<'static>>,
    ranges: Vec<(usize, usize)>,
    running: HashMap<usize, RunningHeading>,
    /// Visible height, for paging.
    pub page: usize,
    /// The oldest loaded line is on screen: time to load an older page.
    pub at_top: bool,
    /// The transcript drew its "working…" line on screen this frame, so
    /// the status bar leaves the same words out.
    activity_shown: bool,
}

/// Only running headings need fresh spans between transcript updates.
struct RunningHeading {
    call: String,
    right: Vec<Span<'static>>,
}

impl RunningHeading {
    fn render(
        &self,
        mut line: Line<'static>,
        tick: usize,
        elapsed: Duration,
        width: usize,
    ) -> Line<'static> {
        line.spans.splice(
            1..2,
            chat_activity_letters(tick)
                .into_iter()
                .chain([Span::raw(" ")]),
        );
        let mut right = self.right.clone();
        if elapsed.as_secs() >= 10 {
            right.push(Span::styled(
                format!("  {}s", elapsed.as_secs()),
                theme::muted(),
            ));
        }
        headline(line.spans, right, width).style(line.style)
    }
}

fn pulse(tick: usize) -> Style {
    match tick % 8 {
        0 | 1 => theme::accent().add_modifier(Modifier::BOLD),
        2 | 3 | 7 => theme::accent(),
        _ => theme::muted().add_modifier(Modifier::DIM),
    }
}

fn pulse_mark(tick: usize) -> &'static str {
    if Colored::ansi_color_disabled_memoized() {
        if tick % 8 < 4 { "● " } else { "○ " }
    } else {
        ""
    }
}

fn chat_activity_letters(tick: usize) -> [Span<'static>; 3] {
    // Hold each letter for two UI ticks (240 ms).
    let active = (tick / 2) % 3;
    std::array::from_fn(|i| {
        let lit = i == active;
        let style = if lit {
            theme::accent().add_modifier(Modifier::BOLD)
        } else {
            theme::muted().add_modifier(Modifier::DIM)
        };
        let letter = if lit && Colored::ansi_color_disabled_memoized() {
            "I"
        } else {
            "i"
        };
        Span::styled(letter, style)
    })
}

fn waiting_spans(app: &App) -> Vec<Span<'static>> {
    let mut spans = Vec::from(chat_activity_letters(app.spinner));
    spans.push(Span::styled(
        format!(" {}…", app.working_reason().unwrap_or("working")),
        Style::new().fg(theme::WARN),
    ));
    spans
}

fn spinner(app: &App) -> &'static str {
    SPINNER[app.spinner % SPINNER.len()]
}

fn spans_width(spans: &[Span<'_>]) -> usize {
    spans.iter().map(|s| text::width(&s.content)).sum()
}

/// Left spans, then right spans flush against `width`; the left side is cut
/// when both do not fit.
fn headline(left: Vec<Span<'static>>, right: Vec<Span<'static>>, width: usize) -> Line<'static> {
    let right_width = spans_width(&right);
    let room = width.saturating_sub(right_width + usize::from(right_width > 0));
    let mut kept = Vec::new();
    let mut used = 0;
    for span in left {
        let w = text::width(&span.content);
        if used + w <= room {
            used += w;
            kept.push(span);
        } else {
            let cut = truncate(&span.content, room.saturating_sub(used));
            used += text::width(&cut);
            kept.push(Span::styled(cut, span.style));
            break;
        }
    }
    kept.push(Span::raw(
        " ".repeat(width.saturating_sub(used + right_width)),
    ));
    kept.extend(right);
    Line::from(kept)
}

fn screen_rows(area: Rect) -> [Rect; 5] {
    Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area)
}

pub fn draw(frame: &mut Frame<'_>, app: &mut App) {
    let [header, rule, body, status, hints] = screen_rows(frame.area());
    draw_header(frame, header, app);
    frame.render_widget(
        Paragraph::new(Span::styled(
            "─".repeat(rule.width as usize),
            theme::faint(),
        )),
        rule,
    );
    draw_view(frame, body, app, true);
    draw_status(frame, status, app);
    draw_hints(frame, hints, app, false);
    draw_popup(frame, app);
}

pub fn draw_split(
    frame: &mut Frame<'_>,
    main: &mut App,
    side: &mut App,
    side_focus: bool,
    divider: &mut Highlight,
) -> Rect {
    let [header, rule, body, status, hints] = screen_rows(frame.area());
    let body = Rect::new(body.x, rule.y, body.width, body.height + rule.height);
    let halves = [Constraint::Percentage(50), Constraint::Percentage(50)];
    let [left, right] = if body.width >= 80 {
        Layout::horizontal(halves).areas(body)
    } else {
        Layout::vertical(halves).areas(body)
    };
    for (area, pane, label, focused) in [
        (left, &mut *main, "Main", !side_focus),
        (right, &mut *side, "Side chat", side_focus),
    ] {
        let title = pane
            .current_meta()
            .map(|meta| meta.display_title())
            .unwrap_or("");
        let borders = if area == right && body.width >= 80 {
            Borders::TOP | Borders::LEFT
        } else {
            Borders::TOP
        };
        let title = if title.is_empty() || title.eq_ignore_ascii_case(label) {
            label.to_owned()
        } else {
            format!("{label} · {title}")
        };
        let block = Block::default()
            .borders(borders)
            .border_style(theme::border(focused))
            .title(format!(" {}{title} ", if focused { "› " } else { "" }));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        draw_view(frame, inner, pane, focused);
    }
    if let Some(elapsed) = divider.elapsed() {
        draw_divider_light(frame, right, body.width >= 80, elapsed);
    }
    let active = if side_focus { side } else { main };
    draw_header(frame, header, active);
    draw_status(frame, status, active);
    draw_hints(frame, hints, active, true);
    draw_popup(frame, active);
    right
}

fn draw_divider_light(frame: &mut Frame<'_>, side: Rect, vertical: bool, elapsed: Duration) {
    if side.is_empty() {
        return;
    }
    let length = if vertical { side.height } else { side.width };
    let head =
        ((u128::from(length) + 3) * elapsed.as_millis() / Highlight::DURATION.as_millis()) as u16;
    for pos in head.saturating_sub(2)..=head.min(length - 1) {
        let point = if vertical {
            (side.x, side.y + pos)
        } else {
            (side.x + pos, side.y)
        };
        let cell = &mut frame.buffer_mut()[point];
        if matches!(cell.symbol(), "│" | "─") {
            if pos == head && Colored::ansi_color_disabled_memoized() {
                cell.set_symbol(if vertical { "┃" } else { "━" });
            }
            cell.set_style(match head - pos {
                0 => theme::lit_accent(),
                1 => theme::accent().add_modifier(Modifier::BOLD),
                _ => theme::accent().add_modifier(Modifier::DIM),
            });
        }
    }
}

fn draw_view(frame: &mut Frame<'_>, body: Rect, app: &mut App, focused: bool) {
    app.cache.activity_shown = false;
    // Until the card or the list, drawn over it, shows one.
    app.approval_seen = None;
    match app.view {
        View::Traces => traces::draw(frame, body, &mut app.traces, now_ms()),
        View::Chat => draw_chat(frame, body, app, focused),
    }
}

// ---------------------------------------------------------------- chrome

fn draw_header(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let mut left = vec![
        Span::styled(" iii ", theme::accent().add_modifier(Modifier::BOLD)),
        Span::styled("harness  ", theme::bold()),
    ];
    match (app.view, app.current_meta()) {
        (View::Traces, _) => left.push(Span::styled("traces", theme::muted())),
        (View::Chat, Some(meta)) => {
            left.push(Span::raw(meta.display_title().to_string()));
            if let Some(parent) = meta.side_parent() {
                left.push(Span::styled(
                    format!("  ↳ side chat of {}", app.session_title(parent)),
                    Style::new().fg(theme::INFO),
                ));
            } else if let Some(parent) = meta.parent_id() {
                left.push(Span::styled(
                    format!("  ↳ sub-agent of {}", app.session_title(parent)),
                    Style::new().fg(theme::INFO),
                ));
            }
        }
        (View::Chat, None) => left.push(Span::styled("new conversation", theme::muted())),
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let root = app.conversation_root().unwrap_or("folder unavailable");
    let cwd = if !home.is_empty()
        && let Ok(rel) = std::path::Path::new(root).strip_prefix(&home)
    {
        std::path::Path::new("~").join(rel).display().to_string()
    } else {
        root.to_owned()
    };
    let mut model = app.model_label();
    let effort = match app.current_meta() {
        Some(meta) if meta.side_parent().is_some() => meta
            .metadata
            .pointer("/side_chat_lock/thinking_level")
            .and_then(serde_json::Value::as_str),
        _ => app.effort.as_deref(),
    };
    if let Some(effort) = effort {
        model.push_str(&format!(" · {effort}"));
    }
    let dot = if app.engine.is_connected() {
        Span::styled("●", Style::new().fg(theme::OK))
    } else {
        Span::styled("○ engine offline", Style::new().fg(theme::ERROR))
    };
    let right = vec![
        Span::styled(truncate(&cwd, 40), theme::faint()),
        Span::styled(format!("   {model}   "), theme::muted()),
        dot,
        Span::raw(" "),
    ];
    frame.render_widget(
        Paragraph::new(headline(left, right, area.width as usize)),
        area,
    );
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

fn separator() -> Span<'static> {
    Span::styled("  ·  ", theme::faint())
}

fn draw_status(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let mut left = vec![Span::raw(" ")];
    if let Some(badge) = mode_badge(app) {
        left.push(badge);
        left.push(Span::raw("  "));
    }
    if app.approval_gate() {
        let (label, color) = match app.permission_mode.as_deref() {
            Some("auto") => ("⏵⏵ auto permissions", theme::OK),
            Some("full") => ("⏵⏵ full permissions", theme::ERROR),
            _ => ("⏵⏵ ask permissions", theme::WARN),
        };
        left.push(Span::styled(label, Style::new().fg(color)));
    } else {
        left.push(Span::styled("approvals off", theme::faint()));
    }
    if app.waiting_for_reply && !app.cache.activity_shown {
        left.push(separator());
        left.extend(waiting_spans(app));
    } else if !app.running_calls.is_empty()
        && let Some(reason) = app.working_reason()
    {
        left.push(separator());
        left.push(Span::styled(reason.to_owned(), theme::muted()));
    }
    let children: Vec<&str> = app
        .tree
        .iter()
        .filter(|n| n.depth > 0)
        .map(|n| n.session_id.as_str())
        .collect();
    // Sub-agents have no list row: their status comes from the live map.
    let running: Vec<String> = children
        .iter()
        .filter(|id| app.session_working(id))
        .map(|id| app.session_title(id))
        .collect();
    if !running.is_empty() {
        left.push(separator());
        left.push(Span::styled(
            format!("{} {}", truncate(&running.join(", "), 28), spinner(app)),
            Style::new().fg(theme::WARN),
        ));
    } else if !children.is_empty() {
        left.push(separator());
        left.push(Span::styled(
            format!("↳ {} sub-agents", children.len()),
            theme::muted(),
        ));
    }
    if app.observer_count > 0 {
        left.push(separator());
        left.push(Span::styled(
            format!(
                "◉ {} observer{}",
                app.observer_count,
                if app.observer_count == 1 { "" } else { "s" }
            ),
            Style::new().fg(theme::INFO),
        ));
    }
    if !app.queued.is_empty() {
        left.push(separator());
        left.push(Span::styled(
            format!("↳ {} queued", app.queued.len()),
            Style::new().fg(theme::INFO),
        ));
    }
    let elsewhere = app.approvals.len() - app.current_approvals().len();
    if elsewhere > 0 {
        left.push(separator());
        left.push(Span::styled(
            format!("⚠ {elsewhere} approval(s) elsewhere :approvals"),
            Style::new().fg(theme::WARN).add_modifier(Modifier::BOLD),
        ));
    }

    let mut right = Vec::new();
    if let Some(context) = app.context.filter(|c| c.usable > 0) {
        let pct = (context.total as f64 / context.usable as f64 * 100.0)
            .round()
            .min(100.0) as usize;
        let filled = (pct + 5) / 10;
        let color = match pct {
            0..=59 => theme::ACCENT,
            60..=84 => theme::WARN,
            _ => theme::ERROR,
        };
        right.push(Span::styled("ctx ", theme::muted()));
        right.push(Span::styled("▰".repeat(filled), Style::new().fg(color)));
        right.push(Span::styled(
            "▱".repeat(10 - filled.min(10)),
            theme::faint(),
        ));
        right.push(Span::styled(format!(" {pct}% "), theme::bold()));
    } else if let Some(window) = app.context_window() {
        right.push(Span::styled(
            format!("window {} ", text::tokens(window)),
            theme::faint(),
        ));
    }
    frame.render_widget(
        Paragraph::new(headline(left, right, area.width as usize)),
        area,
    );
}

/// The keys of [`card_choices`].
fn approval_hint(approval: &Approval) -> &'static str {
    match approval.asks_for_access() {
        true => "1/y allow · 2/n deny · j/k choose",
        false => "1/y allow · 2/a allow for this session · 3/n deny · j/k choose",
    }
}

fn draw_hints(frame: &mut Frame<'_>, area: Rect, app: &App, split: bool) {
    if let Some(input) = &app.command_line {
        let value = input.text();
        let hint = match value.as_str() {
            "" => "  Enter or Tab lists commands",
            "permissions " | "perm " => " manual · auto · full · off",
            "edit " | "e " => " session ID",
            _ => "",
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(":", theme::accent()),
                Span::raw(value),
                Span::styled(hint, theme::faint()),
            ])),
            area,
        );
        let (_, (_, column)) = input.layout(area.width.saturating_sub(1) as usize);
        frame.set_cursor_position((area.x + 1 + column as u16, area.y));
        return;
    }
    let card = app.current_approvals().first().copied();
    let hint = match (app.view, app.focus, app.mode) {
        (View::Traces, _, _) => {
            "/ filter · e errors · enter open · h/l list and tree · r reload · q back"
        }
        (_, _, _) if app.can_return_to_sub_agents() => "← sub-agent tree · ctrl-k actions",
        // A card takes the keys wherever the focus is.
        (_, _, _) if card.is_some() => card.map_or("", approval_hint),
        (_, Focus::Transcript, _) => {
            "ctrl-k actions · j/k move · enter expand · s side chat · i back"
        }
        (_, Focus::Sidebar, _) => {
            "j/k move · enter open · o new · r rename · dd delete · ctrl-w l back"
        }
        (_, _, Mode::Normal) if app.vim => {
            "i insert · : command · ctrl-s sessions · ctrl-g sub-agents · ctrl-t traces · shift-tab permissions · ctrl-o details · ? help"
        }
        _ if app.vim => {
            "ctrl-s sessions · ctrl-g sub-agents · ctrl-t traces · shift-tab permissions · ctrl-o details · esc, : command · F1 help"
        }
        _ => {
            "ctrl-s search · F2 artifacts · ctrl-g sub-agents · ctrl-t traces · shift-tab permissions · ctrl-k commands · F1 help"
        }
    };
    let mut right = Vec::new();
    if !app.pending.is_empty() {
        right.push(Span::styled(format!("{}  ", app.pending), theme::bold()));
    }
    if let Some(notice) = &app.notice {
        let style = match notice.tone {
            Tone::Error => Style::new().fg(theme::ERROR),
            Tone::Warn => Style::new().fg(theme::WARN),
            Tone::Info => Style::new().fg(theme::INFO),
        };
        let room = (area.width as usize).saturating_sub(4).min(90);
        right.push(Span::styled(
            format!("{} ", truncate(&one_line(&notice.text), room)),
            style,
        ));
    }
    let mut left = Vec::new();
    if split {
        left.push(Span::styled(" F3 switch chat ·", theme::accent()));
    }
    left.push(Span::styled(format!(" {hint}"), theme::faint()));
    frame.render_widget(
        Paragraph::new(headline(left, right, area.width as usize)),
        area,
    );
}

// ------------------------------------------------------------------ chat

/// The connect card's title and shortcuts. Enter and Esc act on it only
/// while the field has the focus (see `on_key`); with the transcript or the
/// sidebar focused they do something else, so the card names the key that
/// brings the field back instead.
fn connect_hint(missing: bool, focus: Focus) -> (&'static str, &'static str) {
    let title = if missing {
        "Connect a model"
    } else {
        "Model router unavailable"
    };
    let hint = match (focus, missing) {
        (Focus::Composer, true) => "Enter connect provider · Esc browse sessions",
        (Focus::Composer, false) => "Enter retry · Esc browse sessions",
        _ => "i back to the field",
    };
    (title, hint)
}

fn draw_chat(frame: &mut Frame<'_>, area: Rect, app: &mut App, focused: bool) {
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

    let input_width = main.width.saturating_sub(4) as usize;
    let bottom_height = match &app.ask {
        Some(ask) if !ask.typing_other => ask_height(ask, main.width.saturating_sub(2) as usize),
        _ => {
            let (lines, _) = app.composer.layout(input_width);
            lines.len().clamp(1, 8) as u16 + 2
        }
    };
    // The card grows with the arguments it shows, plus its two borders.
    let approval_lines = app
        .current_approvals()
        .first()
        .map(|approval| approval_lines(app, approval, main.width.saturating_sub(2) as usize))
        .unwrap_or_default();
    let approval_height = if approval_lines.is_empty() {
        0
    } else {
        u16::try_from(approval_lines.len() + 2).unwrap_or(u16::MAX)
    };
    let queue_height = (app.queued.len() + app.held_messages().len()).min(3) as u16;
    let connect_height = if focused && app.onboarding_card_visible() && app.popup.is_none() {
        if app.connection.status == ModelStatus::Checking {
            1
        } else if main.width < 46 {
            4
        } else {
            3
        }
    } else {
        0
    };
    let [transcript, approval, queue, connect, bottom] = Layout::vertical([
        Constraint::Min(3),
        Constraint::Length(approval_height),
        Constraint::Length(queue_height),
        Constraint::Length(connect_height),
        Constraint::Length(bottom_height),
    ])
    .areas(main);

    draw_transcript(frame, transcript, app);
    if approval_height > 0 {
        draw_approval(frame, approval, app, approval_lines);
    }
    if queue_height > 0 {
        draw_queue(frame, queue, app);
    }
    if connect_height > 0 {
        match app.connection.status {
            ModelStatus::Checking => frame.render_widget(
                Paragraph::new(connect_progress(app.spinner, " Checking models…")),
                connect,
            ),
            ModelStatus::Missing | ModelStatus::Unavailable => {
                let (title, hint) =
                    connect_hint(app.connection.status == ModelStatus::Missing, app.focus);
                frame.render_widget(
                    Paragraph::new(hint)
                        .wrap(Wrap { trim: false })
                        .block(popup_block(title)),
                    connect,
                );
            }
            ModelStatus::Ready => {}
        }
    }
    match &app.ask {
        Some(ask) if !ask.typing_other => draw_ask(frame, bottom, ask),
        _ => draw_composer(frame, bottom, app, focused),
    }
    // An approval card takes every key and sits where the list opens: the list
    // would cover what the person is asked to allow.
    if focused
        && approval_height == 0
        && let Some(suggest) = &app.suggest
    {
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
            let is_current = Some(session.session_id.as_str()) == app.current.as_deref();
            let title_style = if is_current {
                theme::accent().add_modifier(Modifier::BOLD)
            } else {
                Style::new()
            };
            let mut details = Vec::new();
            let nodes = app.sub_agents.descendants(&session.session_id);
            if !nodes.is_empty() {
                let active = nodes
                    .iter()
                    .filter(|n| app.session_working(&n.session_id))
                    .count();
                details.extend(sub_agent_badge(active, nodes.len(), app.spinner, true));
                details.push(Span::raw(" · "));
            }
            details.push(Span::styled(ago(session.updated_at, now), theme::faint()));
            ListItem::new(headline(
                vec![
                    Span::styled(format!("{glyph} "), style),
                    Span::styled(session.display_title().to_string(), title_style),
                ],
                details,
                width,
            ))
        })
        .collect();
    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(theme::border(focused))
                .title(format!(" Conversations ({}) ", sessions.len())),
        )
        .highlight_style(theme::selected().add_modifier(Modifier::BOLD));
    let mut state = ListState::default().with_selected(if focused {
        Some(app.sidebar_sel)
    } else {
        current_index
    });
    frame.render_stateful_widget(list, area, &mut state);
}

// ------------------------------------------------------------ transcript

fn gutter() -> Span<'static> {
    Span::raw(" ")
}

fn kind_style(kind: Kind) -> Style {
    match kind {
        Kind::Muted => theme::muted(),
        Kind::Ok => Style::new().fg(theme::OK),
        Kind::Warn => Style::new().fg(theme::WARN),
        Kind::Error => Style::new().fg(theme::ERROR),
    }
}

fn bullet(status: CallStatus) -> Span<'static> {
    let (symbol, color) = match status {
        CallStatus::Running => ("iii ", theme::ACCENT),
        CallStatus::Ok => ("✓ ", theme::OK),
        CallStatus::Error => ("× ", theme::ERROR),
    };
    Span::styled(symbol, Style::new().fg(color))
}

/// The `⎿` elbow that opens a call's detail, and the indent that follows.
fn elbow() -> [Span<'static>; 2] {
    [gutter(), Span::styled("  ⎿  ", theme::faint())]
}

fn indent() -> [Span<'static>; 2] {
    [gutter(), Span::raw("     ")]
}

fn user_lines(text: &str, chips: &[String], width: usize, pending: bool) -> Vec<Line<'static>> {
    let first = [
        gutter(),
        Span::styled(
            "› ",
            Style::new().fg(theme::USER).add_modifier(Modifier::BOLD),
        ),
    ];
    let rest = [gutter(), Span::raw("  ")];
    let style = if pending {
        theme::muted()
    } else {
        theme::bold()
    };
    let mut lines = wrap(&[(text.to_string(), style)], width, &first, &rest);
    if !chips.is_empty() {
        lines.push(Line::from(vec![
            gutter(),
            Span::raw("  "),
            Span::styled(format!("⎘ {}", chips.join(" · ")), theme::muted()),
        ]));
    }
    if pending {
        lines.push(Line::from(vec![
            gutter(),
            Span::raw("  "),
            Span::styled("sending…", theme::faint()),
        ]));
    }
    lines
}

fn build_lines(
    app: &App,
    width: usize,
    running: &mut HashMap<usize, RunningHeading>,
) -> (Vec<Line<'static>>, Vec<(usize, usize)>) {
    let mut lines: Vec<Line<'static>> = Vec::new();
    if app.transcript.has_more {
        lines.push(Line::from(Span::styled(
            if app.transcript.loading_older {
                " ↑ loading earlier messages…"
            } else {
                " ↑ earlier messages (scroll up or gg)"
            },
            theme::faint(),
        )));
    }
    let selected = if app.focus == Focus::Transcript {
        app.sel_item
    } else {
        None
    };
    let mut ranges = Vec::with_capacity(app.items.len());
    for (i, item) in app.items.iter().enumerate() {
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        let start = lines.len();
        let expanded = app.verbose || app.expanded.contains(item.key());
        item_lines(
            item,
            expanded,
            app.conversation_root().unwrap_or(""),
            width,
            &mut lines,
            running,
        );
        let end = lines.len();
        if selected == Some(i) {
            for line in &mut lines[start..end] {
                if let Some(first) = line.spans.first_mut() {
                    if first.content.starts_with(' ') {
                        first.content.to_mut().replace_range(..1, "┃");
                        first.style = theme::accent();
                    } else {
                        *first = Span::styled("┃", theme::accent());
                    }
                }
                line.style = theme::selected();
            }
        }
        ranges.push((start, end));
    }
    (lines, ranges)
}

fn item_lines(
    item: &Item,
    expanded: bool,
    cwd: &str,
    width: usize,
    out: &mut Vec<Line<'static>>,
    running: &mut HashMap<usize, RunningHeading>,
) {
    match item {
        Item::User { text, chips, .. } => out.extend(user_lines(text, chips, width, false)),
        Item::Text { text, .. } => out.extend(markdown::render(text, width, &[gutter()])),
        Item::Thinking { text, .. } => {
            let style = theme::muted().add_modifier(Modifier::ITALIC);
            let count = text.lines().count();
            let mut spans = vec![
                gutter(),
                Span::styled(
                    format!(
                        "∴ Thought · {count} line{}",
                        if count == 1 { "" } else { "s" }
                    ),
                    style,
                ),
            ];
            if !expanded {
                spans.push(Span::styled("   ctrl-o shows it", theme::faint()));
            }
            out.push(Line::from(spans));
            if expanded {
                out.extend(wrap_plain(text, width, style, &[gutter(), Span::raw("  ")]));
            }
        }
        Item::Call(call) => call_lines(call, expanded, cwd, width, out, running),
        Item::Group { calls, .. } => group_lines(calls, expanded, cwd, width, out, running),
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

/// `(target)`, or the call's description in gray when the arguments are
/// not loaded.
fn target_spans(call: &CallView, target: &str) -> Vec<Span<'static>> {
    if !target.is_empty() {
        return vec![Span::raw(format!("({target})"))];
    }
    call.description
        .as_deref()
        .map(|d| vec![Span::styled(format!("  {}", one_line(d)), theme::muted())])
        .unwrap_or_default()
}

fn tool_heading(
    out: &mut Vec<Line<'static>>,
    running: &mut HashMap<usize, RunningHeading>,
    call: Option<&CallView>,
    left: Vec<Span<'static>>,
    right: Vec<Span<'static>>,
    width: usize,
) {
    if let Some(c) = call.filter(|c| c.result.is_none()) {
        running.insert(
            out.len(),
            RunningHeading {
                call: c.key.clone(),
                right,
            },
        );
        out.push(Line::from(left));
    } else {
        out.push(headline(left, right, width));
    }
}

fn call_lines(
    call: &CallView,
    expanded: bool,
    cwd: &str,
    width: usize,
    out: &mut Vec<Line<'static>>,
    running: &mut HashMap<usize, RunningHeading>,
) {
    let (verb, target) = present::title(call, cwd);
    let (summary, kind) = present::outcome(call);
    let status = if kind == Kind::Error {
        CallStatus::Error
    } else {
        call.status()
    };
    let mut left = vec![gutter(), bullet(status), Span::styled(verb, theme::bold())];
    left.extend(target_spans(call, &target));
    let diff = present::diff(call);
    let is_edit = !diff.is_empty() && call.status() != CallStatus::Error;
    let mut right = Vec::new();
    let (adds, dels) = present::diff_counts(&diff);
    // A diff of operations alone (regex replaces) has no counts to show.
    if is_edit && adds + dels > 0 {
        right.push(Span::styled(format!("+{adds}"), Style::new().fg(theme::OK)));
        right.push(Span::styled(
            format!(" −{dels}"),
            Style::new().fg(theme::ERROR),
        ));
    }
    let compact = !expanded && !is_edit;
    if compact {
        if call.result.is_some() {
            left.push(Span::styled(format!(" · {summary}"), kind_style(kind)));
        }
        right.push(Span::styled(" Enter ›", theme::muted()));
    }
    if call.child_session().is_some() {
        right.push(Span::styled("  o opens", Style::new().fg(theme::INFO)));
    }
    tool_heading(out, running, Some(call), left, right, width);

    if compact {
        return;
    }
    let room = width.saturating_sub(7);
    if is_edit {
        let limit = if expanded {
            MAX_DETAIL_LINES
        } else {
            COLLAPSED_DIFF_LINES
        };
        for (i, (kind, line)) in diff.iter().take(limit).enumerate() {
            let (mark, style) = match kind {
                DiffKind::Add => ("+ ", theme::added()),
                DiffKind::Removed(_) => ("- ", theme::removed()),
                DiffKind::Hunk => ("@@ ", theme::faint()),
                DiffKind::Op => ("~ ", theme::muted()),
            };
            let body = truncate(&format!("{mark}{line}"), room);
            let pad = room.saturating_sub(text::width(&body));
            let prefix = if i == 0 { elbow() } else { indent() };
            let mut spans = prefix.to_vec();
            spans.push(Span::styled(format!("{body}{}", " ".repeat(pad)), style));
            out.push(Line::from(spans));
        }
        if diff.len() > limit {
            let mut spans = indent().to_vec();
            spans.push(Span::styled(
                format!("… {} more lines   ctrl-o expands", diff.len() - limit),
                theme::faint(),
            ));
            out.push(Line::from(spans));
        }
    } else {
        let mut spans = elbow().to_vec();
        spans.push(Span::styled(truncate(&summary, room), kind_style(kind)));
        out.push(Line::from(spans));
        out.extend(output_preview(call, room));
    }
    if expanded {
        detail_lines(call, width, out);
    }
}

/// The first lines a shell command printed, under its outcome.
fn output_preview(call: &CallView, room: usize) -> Vec<Line<'static>> {
    let Some(result) = call.result.as_ref().filter(|r| !r.elided) else {
        return Vec::new();
    };
    if call.function_id != "shell::exec" {
        return Vec::new();
    }
    let Ok(value) = serde_json::from_str::<Value>(&result.text) else {
        return Vec::new();
    };
    let failed = !present::exec_succeeded(&value);
    let (stream, style) = if failed {
        ("stderr", Style::new().fg(theme::ERROR))
    } else {
        ("stdout", theme::muted())
    };
    let body = strip_ansi(value.get(stream).and_then(Value::as_str).unwrap_or(""));
    let lines: Vec<&str> = body.lines().filter(|l| !l.trim().is_empty()).collect();
    let mut out: Vec<Line<'static>> = lines
        .iter()
        .take(COLLAPSED_OUTPUT_LINES)
        .map(|line| {
            let mut spans = indent().to_vec();
            spans.push(Span::styled(truncate(line, room), style));
            Line::from(spans)
        })
        .collect();
    if lines.len() > COLLAPSED_OUTPUT_LINES {
        let mut spans = indent().to_vec();
        spans.push(Span::styled(
            format!(
                "… {} more lines   ctrl-o expands",
                lines.len() - COLLAPSED_OUTPUT_LINES
            ),
            theme::faint(),
        ));
        out.push(Line::from(spans));
    }
    out
}

/// Whether a call failed, by its result's error flag or by what its outcome
/// reads: a failed call whose result body was elided reads only "done".
fn call_failed(call: &CallView) -> bool {
    call.status() == CallStatus::Error || present::outcome(call).1 == Kind::Error
}

fn group_lines(
    calls: &[CallView],
    expanded: bool,
    cwd: &str,
    width: usize,
    out: &mut Vec<Line<'static>>,
    headings: &mut HashMap<usize, RunningHeading>,
) {
    let running = calls.iter().find(|c| c.status() == CallStatus::Running);
    let failed = calls.iter().filter(|c| call_failed(c)).count();
    let status = if running.is_some() {
        CallStatus::Running
    } else if failed > 0 {
        CallStatus::Error
    } else {
        CallStatus::Ok
    };
    let mut left = vec![gutter(), bullet(status)];
    if let Some(current) = running {
        let (verb, target) = present::title(current, cwd);
        left.push(Span::styled(verb, theme::bold()));
        left.extend(target_spans(current, &target));
    } else {
        let (lookups, commands): (Vec<_>, Vec<_>) =
            calls.iter().partition(|c| c.function_id != "shell::exec");
        let lookups_empty = lookups.is_empty();
        if !lookups_empty {
            left.push(Span::styled(
                format!("Explored {}", present::group_summary(lookups.into_iter())),
                theme::bold(),
            ));
        }
        if let Some(last) = commands.last() {
            if !lookups_empty {
                left.push(Span::styled(" · ", theme::muted()));
            }
            if commands.len() > 1 {
                left.push(Span::styled(
                    format!("{} commands · ", commands.len()),
                    theme::muted(),
                ));
            }
            let cmd = commands
                .iter()
                .rev()
                .find(|c| call_failed(c))
                .unwrap_or(last);
            let (_, target) = present::title(cmd, cwd);
            let (summary, kind) = present::outcome(cmd);
            left.push(Span::styled(
                format!("{target} · {summary}"),
                kind_style(kind),
            ));
        }
    }
    let mut right = Vec::new();
    if failed > 0 {
        right.push(Span::styled(
            format!("{failed} failed "),
            Style::new().fg(theme::ERROR),
        ));
    }
    if !expanded {
        right.push(Span::styled(" Enter ›", theme::muted()));
    }
    tool_heading(out, headings, running, left, right, width);
    if !expanded {
        return;
    }
    for call in calls {
        let (verb, target) = present::title(call, cwd);
        let (summary, kind) = present::outcome(call);
        let status = if kind == Kind::Error {
            CallStatus::Error
        } else {
            call.status()
        };
        let mut left = vec![Span::raw("     "), bullet(status)];
        left.push(Span::styled(verb, theme::bold()));
        left.extend(target_spans(call, &target));
        tool_heading(
            out,
            headings,
            Some(call),
            left,
            vec![Span::styled(truncate(&summary, 40), kind_style(kind))],
            width,
        );
        // Each member's input and output, so a grouped call can be read
        // as fully as a lone one.
        detail_lines(call, width, out);
    }
}

fn push_limited(out: &mut Vec<Line<'static>>, lines: Vec<Line<'static>>, max: usize) {
    let total = lines.len();
    out.extend(lines.into_iter().take(max));
    if total > max {
        let mut spans = indent().to_vec();
        spans.push(Span::styled(
            format!("… {} more lines", total - max),
            theme::faint(),
        ));
        out.push(Line::from(spans));
    }
}

/// The full input and output of an expanded call.
fn detail_lines(call: &CallView, width: usize, out: &mut Vec<Line<'static>>) {
    let prefix = [
        gutter(),
        Span::raw("     "),
        Span::styled("│ ", theme::faint()),
    ];
    let header = |label: &str, style: Style| {
        Line::from(vec![
            gutter(),
            Span::raw("     "),
            Span::styled(label.to_string(), style),
        ])
    };
    let loading = || {
        Line::from(
            [
                prefix.to_vec(),
                vec![Span::styled("loading…", theme::faint())],
            ]
            .concat(),
        )
    };
    out.push(header(
        &format!("input · {}", call.function_id),
        theme::accent(),
    ));
    if call.elided {
        out.push(loading());
    } else {
        let pretty = serde_json::to_string_pretty(&call.arguments).unwrap_or_default();
        push_limited(
            out,
            wrap_hard(&pretty, width, Style::new(), &prefix),
            MAX_DETAIL_LINES,
        );
    }
    let Some(result) = &call.result else {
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
        out.push(loading());
        return;
    }
    push_limited(
        out,
        result_lines(&result.text, &result.details, width, &prefix),
        MAX_DETAIL_LINES,
    );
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
    let row = |label: &str, value: String| {
        Line::from(vec![
            gutter(),
            Span::styled(format!("{label:<8}"), theme::muted()),
            Span::raw(value),
        ])
    };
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
        row("agent", agent),
        row("model", app.model_label()),
        row(
            "folder",
            app.conversation_root().unwrap_or("unavailable").to_owned(),
        ),
        Line::default(),
    ];
    lines.extend(wrap_plain(
        "Describe a task. @ mentions a file and / lists commands and skills. Ctrl-S opens an earlier conversation; F1 lists every shortcut.",
        width,
        theme::muted(),
        &[gutter()],
    ));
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
        let mut spans = vec![gutter()];
        spans.extend(chat_activity_letters(app.spinner));
        spans.push(Span::styled(" loading the conversation…", theme::muted()));
        frame.render_widget(Paragraph::new(Line::from(spans)), area);
        return;
    }

    let key = (app.transcript.version, app.view_version, area.width);
    if app.cache.key != Some(key) {
        let mut running = HashMap::new();
        let (lines, ranges) = build_lines(app, width, &mut running);
        app.cache.running = running;
        app.cache.lines = lines;
        app.cache.ranges = ranges;
        app.cache.key = Some(key);
    }

    let mut extra: Vec<Line<'static>> = Vec::new();
    if let Some((_, text)) = &app.pending_user {
        extra.push(Line::default());
        extra.extend(user_lines(text, &[], width, true));
    }
    if app.waiting_for_reply {
        extra.push(Line::default());
        let mut spans = vec![gutter()];
        spans.extend(waiting_spans(app));
        spans.push(Span::styled("  ctrl-c stops", theme::faint()));
        extra.push(Line::from(spans));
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
    // The activity line is the last one: on screen only at the bottom.
    app.cache.activity_shown = app.waiting_for_reply && app.scroll == 0;
    app.cache.at_top = top == 0;

    let visible: Vec<Line<'static>> = (top..(top + height).min(total))
        .map(|i| {
            if i < cached {
                let line = app.cache.lines[i].clone();
                if let Some(heading) = app.cache.running.get(&i) {
                    let elapsed = app
                        .running_calls
                        .get(&heading.call)
                        .map(Instant::elapsed)
                        .unwrap_or_default();
                    heading.render(line, app.spinner, elapsed, width)
                } else {
                    line
                }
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

// ------------------------------------------------------------ approval

fn draw_approval(frame: &mut Frame<'_>, area: Rect, app: &mut App, lines: Vec<Line<'static>>) {
    let pending = app.current_approvals();
    let Some(approval) = pending.first() else {
        return;
    };
    let warn = Style::new().fg(theme::WARN);
    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(warn)
        .title(Span::styled(
            format!(" Allow {}? ", approval.function_id),
            warn.add_modifier(Modifier::BOLD),
        ));
    if pending.len() > 1 {
        block = block.title(
            Line::from(Span::styled(
                format!(" 1 of {} ", pending.len()),
                theme::muted(),
            ))
            .right_aligned(),
        );
    }
    // The summary's line, then the target's.
    let inner = block.inner(area);
    let target = target_lines(approval, inner.width as usize, "   ");
    let seen = target.len() < inner.height as usize && fits(&target, inner.width);
    let seen = seen.then(|| (approval_key(approval), approval.target()));
    app.approval_seen = seen;
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

/// `Approval::target` on lines of its own and never cut: an allow made here
/// says that the person saw it.
fn target_lines(approval: &Approval, width: usize, indent: &'static str) -> Vec<Line<'static>> {
    let warn = Style::new().fg(theme::WARN);
    let lines = approval.target().into_iter();
    lines
        .flat_map(|text| wrap_hard(&text, width, warn, &[Span::raw(indent)]))
        .collect()
}

fn fits(lines: &[Line<'_>], width: u16) -> bool {
    lines.iter().all(|line| line.width() <= width as usize)
}

/// The approval card's lines at `width`: a one-line summary, the arguments
/// (the summary can hide what the call would really do), and the three
/// choices.
fn approval_lines(app: &App, approval: &Approval, width: usize) -> Vec<Line<'static>> {
    let call = CallView {
        key: approval.function_call_id.clone(),
        entry_id: String::new(),
        function_id: approval.function_id.clone(),
        description: None,
        arguments: approval.arguments.clone(),
        elided: false,
        result: None,
    };
    let (verb, target) = present::title(&call, app.conversation_root().unwrap_or(""));
    let preview = if call.function_id == "shell::exec" {
        format!("$ {target}")
    } else if target.is_empty() {
        verb
    } else {
        format!("{verb}({target})")
    };
    let origin = if app.current.as_deref() == Some(approval.session_id.as_str()) {
        String::new()
    } else {
        format!("from {} ", app.session_title(&approval.session_id))
    };
    let mut lines = vec![headline(
        vec![Span::raw(" "), Span::styled(preview, theme::bold())],
        vec![Span::styled(origin, theme::faint())],
        width,
    )];
    lines.extend(target_lines(approval, width, "   "));
    if !approval.arguments.is_null() {
        let compact = serde_json::to_string(&approval.arguments).unwrap_or_default();
        let arguments = wrap_hard(&compact, width, theme::muted(), &[Span::raw("   ")]);
        let total = arguments.len();
        lines.extend(arguments.into_iter().take(APPROVAL_ARGUMENT_LINES));
        if total > APPROVAL_ARGUMENT_LINES {
            lines.push(Line::from(vec![
                Span::raw("   "),
                Span::styled(
                    format!(
                        "… {} more lines (Ctrl-K, Pending approvals)",
                        total - APPROVAL_ARGUMENT_LINES
                    ),
                    theme::faint(),
                ),
            ]));
        }
    }
    lines.push(Line::default());
    let options = card_choices(approval).iter().map(|choice| match choice {
        Decision::Allow if approval.asks_for_access() => {
            ("Yes, for this call only".to_string(), "y")
        }
        Decision::Allow => ("Yes".to_string(), "y"),
        Decision::AllowForSession => (
            format!(
                "Yes, and don't ask again for {} in this session",
                approval.function_id
            ),
            "a",
        ),
        Decision::Deny => ("No, and tell the agent what to do instead".to_string(), "n"),
    });
    for (i, (label, key)) in options.enumerate() {
        let selected = i == app.approval_sel;
        let style = if selected {
            theme::accent().add_modifier(Modifier::BOLD)
        } else {
            Style::new()
        };
        lines.push(Line::from(vec![
            Span::styled(if selected { " › " } else { "   " }, theme::accent()),
            Span::styled(format!("{}. {label}", i + 1), style),
            Span::styled(format!("   {key}"), theme::faint()),
        ]));
    }
    lines
}

fn draw_queue(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let width = area.width as usize;
    let row = |label: &'static str, id: &str, text: &str, editable: bool| {
        let editing = app.editing_queued() == Some(id);
        let hint = if editing {
            Span::styled("editing", theme::accent())
        } else if editable {
            Span::styled("↑ edits it", theme::faint())
        } else {
            Span::raw("")
        };
        headline(
            vec![
                Span::styled(label, Style::new().fg(theme::INFO)),
                Span::styled(one_line(text), theme::muted()),
            ],
            vec![hint, Span::raw(" ")],
            width,
        )
    };
    // The engine's queue first, then what this TUI holds back until the
    // chosen permission mode is set: the order they will be sent in.
    let lines: Vec<Line<'_>> = app
        .queued
        .iter()
        .map(|q| row("  ↳ queued  ", &q.entry_id, &q.text(), q.is_direct()))
        .chain(
            app.held_messages()
                .iter()
                .map(|h| row("  ↳ held  ", &h.id, &h.text, true)),
        )
        .take(3)
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_composer(frame: &mut Frame<'_>, area: Rect, app: &mut App, pane_focused: bool) {
    let focused = pane_focused
        && app.focus == Focus::Composer
        && app.popup.is_none()
        && app.command_line.is_none()
        && app.current_approvals().is_empty()
        && app.view == View::Chat;
    let border = match (focused, app.vim && app.mode == Mode::Normal) {
        (true, true) => theme::accent(),
        (true, false) => theme::muted(),
        (false, _) => theme::faint(),
    };
    let flash = if focused && matches!(app.field_owner(), ComposerOwner::Draft) {
        app.summary_light
            .elapsed()
            .map(|elapsed| elapsed.as_millis())
    } else {
        None
    };
    let border = match flash {
        Some(160..500) => theme::lit_accent(),
        Some(670..) => theme::accent().add_modifier(Modifier::DIM),
        Some(_) => theme::accent(),
        None => border,
    };
    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_type(
            if matches!(flash, Some(160..500)) && Colored::ansi_color_disabled_memoized() {
                BorderType::Double
            } else {
                BorderType::Rounded
            },
        )
        .border_style(border);
    // The title is the top owner's: an answer typed during a queued edit
    // shows as an answer, the edit waits under it.
    let title = match app.field_owner() {
        ComposerOwner::QueuedEdit { .. } => {
            Some(" Editing the queued message · Enter saves · Ctrl-C cancels ".to_string())
        }
        ComposerOwner::Answer => app.ask.as_ref().map(|ask| {
            format!(
                " Answer to “{}” · Enter answers · Esc back to the options ",
                ask.question().map_or("", |q| q.header.as_str())
            )
        }),
        ComposerOwner::Draft => None,
    };
    if let Some(title) = title {
        block = block.title(Span::styled(title, theme::accent()));
    }
    let inner = block.inner(area);
    let (lines, (row, column)) = app.composer.layout(inner.width.saturating_sub(2) as usize);
    let height = inner.height.max(1) as usize;
    let first = row.saturating_sub(height - 1);
    let prompt = |i: usize| Span::styled(if i == 0 { "> " } else { "  " }, theme::accent());
    let text: Vec<Line<'_>> = if app.composer.is_empty() && app.mode == Mode::Insert {
        vec![Line::from(vec![
            prompt(0),
            Span::styled(
                "Type a message — @ file, / command, ctrl-v image",
                theme::faint(),
            ),
        ])]
    } else {
        lines
            .into_iter()
            .enumerate()
            .skip(first)
            .take(height)
            .map(|(i, line)| Line::from(vec![prompt(i), Span::raw(line)]))
            .collect()
    };
    frame.render_widget(Paragraph::new(text).block(block), area);
    if focused {
        frame.set_cursor_position((inner.x + 2 + column as u16, inner.y + (row - first) as u16));
    }
}

fn ask_height(ask: &AskState, width: usize) -> u16 {
    if ask.question().is_none() {
        return 3;
    }
    // the card's rows plus its two borders
    (ask_lines(ask, width).0.len() + 2) as u16
}

/// The question card's body, and the rows of the selected choice in it.
fn ask_lines(ask: &AskState, width: usize) -> (Vec<Line<'static>>, std::ops::Range<usize>) {
    let Some(question) = ask.question() else {
        return (Vec::new(), 0..0);
    };
    let mut lines = wrap_plain(&question.question, width, theme::bold(), &[]);
    let mut selected = 0..0;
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
        let indent = 2 + text::width(&mark);
        let first = [Span::styled(cursor, theme::accent())];
        let rest = [Span::raw(" ".repeat(indent))];
        let mut runs = vec![(format!("{mark}{}", option.label), style)];
        let cap = wrap(&runs, width, &first, &rest).len() + ASK_DESCRIPTION_ROWS;
        runs.extend(option.description.as_deref().map(|d| {
            // More columns than `cap` rows can hold, so the row cap below still decides.
            let room = (cap + 1) * width;
            (
                truncate(&format!(" — {}", one_line(d)), room),
                theme::muted(),
            )
        }));
        let mut rows = wrap(&runs, width, &first, &rest);
        if rows.len() > cap {
            rows.truncate(cap);
            let last = rows.pop().unwrap_or_default();
            let text: String = last
                .spans
                .iter()
                .skip(1)
                .map(|s| s.content.as_ref())
                .collect();
            let room = width.saturating_sub(indent);
            rows.push(Line::from(vec![
                rest[0].clone(),
                Span::styled(truncate(&format!("{text}…"), room), theme::muted()),
            ]));
        }
        if i == ask.sel {
            selected = lines.len()..lines.len() + rows.len();
        }
        lines.extend(rows);
    }
    let other = question.options.len();
    if ask.sel == other {
        selected = lines.len()..lines.len() + 1;
    }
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
    (lines, selected)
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
    let (lines, selected) = ask_lines(ask, inner.width as usize);
    // A card the layout cut short scrolls to show the selected choice, or its first row.
    let scroll = selected
        .end
        .saturating_sub(inner.height as usize)
        .min(selected.start);
    frame.render_widget(
        Paragraph::new(lines)
            .block(block)
            .scroll((u16::try_from(scroll).unwrap_or(u16::MAX), 0)),
        area,
    );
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
            ListItem::new(headline(
                vec![Span::raw(item.label.clone())],
                vec![Span::styled(item.detail.clone(), theme::muted())],
                inner_width,
            ))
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
            ("Ctrl-S", "search sessions · L/→ opens sub-agents"),
            ("F3", "switch between main and side chat"),
            ("F2", "conversation artifacts and image previews"),
            ("Ctrl-N  Ctrl-P", "new conversation · switch model"),
            ("Ctrl-G  Ctrl-T", "sub-agents · traces"),
            ("Ctrl-O", "expand every call and thought"),
            ("Shift-Tab", "permissions: ask · auto · full"),
            (":", "Enter lists commands · Tab completes a name"),
            ("Ctrl-K", "search commands (:commands)"),
            ("Ctrl-W h j k l", "move between panes (Ctrl-W o: list)"),
            ("Ctrl-C", "clear the field · stop the turn · twice: quit"),
            ("PgUp PgDn", "scroll the transcript"),
        ],
    ),
    (
        "Message · INSERT",
        &[
            ("Enter", "send (queued while a turn runs)"),
            ("Alt-Enter Ctrl-J", "new line"),
            ("↑", "edit the queued message, then sent history"),
            ("@  /", "mention a file · commands and skills"),
            ("Ctrl-V Alt-V", "paste an image (also in NORMAL)"),
            ("Esc", "NORMAL mode"),
        ],
    ),
    (
        "Message · NORMAL",
        &[
            ("i a I A o O", "insert"),
            (
                "h l w b e 0 ^ $ gg G",
                "move (j/k past the edge: sent history)",
            ),
            ("x X D C s S", "delete · change"),
            ("d c y + motion", "dd cc yy dw cw y$ … with counts"),
            ("p P  u Ctrl-R", "paste · undo · redo"),
        ],
    ),
];

const HELP_RIGHT: &[HelpSection] = &[
    (
        "Approval card",
        &[
            ("1 y", "allow once"),
            ("2 a", "allow the function for this session"),
            ("3 n", "deny, then tell the agent what to do"),
            ("", "a folder: 1 y allow once, 2 n deny"),
            ("j k Enter", "choose"),
        ],
    ),
    (
        "Transcript (Tab or Ctrl-W k)",
        &[
            ("j k  { }", "blocks · previous/next message"),
            ("gg G", "first · last"),
            ("Ctrl-D Ctrl-U", "half page (Ctrl-F Ctrl-B page)"),
            ("Enter za l h", "toggle · open · close a call or thought"),
            ("zR zM", "expand · collapse everything"),
            ("o gd", "open the sub-agent of a harness::spawn"),
            ("s", "ask about this message in a side chat"),
            (":changes", "review this turn's edits by file"),
            ("t", "traces of this conversation"),
        ],
    ),
    (
        "Traces",
        &[
            ("j k gg G", "move"),
            ("/ e", "filter by name · errors only"),
            ("Enter", "open the trace · span details"),
            ("h l Tab", "list · span tree"),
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
                Span::styled(format!("  {key:<21}"), theme::bold()),
                Span::raw(*what),
            ]));
        }
        lines.push(Line::default());
    }
    lines
}

/// Every pending approval; the selected one with all its arguments. The
/// lines are wrapped here, so the selected block's rows are known and the
/// list scrolls to keep it on screen.
fn draw_approvals(frame: &mut Frame<'_>, screen: Rect, app: &mut App, key: Option<&ApprovalKey>) {
    let width = 90.min(screen.width.saturating_sub(2));
    let inner_width = width.saturating_sub(2) as usize;
    let selected = key.and_then(|k| app.approval_index(k));
    let mut lines = Vec::new();
    let mut range = None;
    let mut target = Vec::new();
    for (i, approval) in app.approvals.iter().enumerate() {
        let is_selected = selected == Some(i);
        let start = lines.len();
        let style = if is_selected {
            theme::accent().add_modifier(Modifier::BOLD)
        } else {
            Style::new()
        };
        lines.push(headline(
            vec![
                Span::styled(if is_selected { "› " } else { "  " }, theme::accent()),
                Span::styled(approval.function_id.clone(), style),
            ],
            vec![Span::styled(
                truncate(&app.session_title(&approval.session_id), 40),
                theme::muted(),
            )],
            inner_width,
        ));
        if is_selected {
            target = target_lines(approval, inner_width, "    ");
            lines.extend(target.iter().cloned());
            let pretty = serde_json::to_string_pretty(&approval.arguments).unwrap_or_default();
            lines.extend(wrap_hard(
                &pretty,
                inner_width,
                theme::muted(),
                &[Span::raw("    ")],
            ));
            range = Some((start, lines.len()));
        }
    }
    // Borders and the hint line around the list.
    let height = u16::try_from(lines.len() + 3).unwrap_or(u16::MAX);
    let area = centered(screen, width, height);
    frame.render_widget(Clear, area);
    let block = popup_block("Pending approvals");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [list, footer] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
    let view = list.height as usize;
    let (scroll, detail) = approvals_scroll(range, view, app.approval_detail_scroll);
    app.approval_detail_scroll = detail;
    let approval = selected.and_then(|i| app.approvals.get(i));
    let seen = range.zip(approval).filter(|((start, _), _)| {
        // The target's lines come right after the request's first.
        let first = start + 1;
        first >= scroll && first + target.len() <= scroll + view && fits(&target, list.width)
    });
    let seen = seen.map(|(_, approval)| (approval_key(approval), approval.target()));
    app.approval_seen = seen;
    let scrollable = range.is_some_and(|(start, end)| end - start > view);
    let hint = if key.is_some() && selected.is_none() {
        "the selected request was answered · j/k chooses · Esc closes"
    } else if scrollable {
        "y/Enter approves · n denies · j/k chooses · PgDn/PgUp scroll · Esc closes"
    } else {
        "y/Enter approves · n denies · j/k chooses · Esc closes"
    };
    frame.render_widget(
        Paragraph::new(lines).scroll((u16::try_from(scroll).unwrap_or(u16::MAX), 0)),
        list,
    );
    frame.render_widget(
        Paragraph::new(Span::styled(format!(" {hint}"), theme::faint())),
        footer,
    );
}

/// The list scroll that keeps the selected block (`range` of lines) on
/// screen, and the argument scroll actually applied. A block that fits is
/// shown whole, with no argument scroll; a taller one starts at its first
/// line and its arguments scroll, at most to the block's last screenful.
fn approvals_scroll(range: Option<(usize, usize)>, view: usize, detail: usize) -> (usize, usize) {
    let Some((start, end)) = range else {
        return (0, 0);
    };
    let height = end - start;
    if height <= view {
        return (end.saturating_sub(view), 0);
    }
    let detail = detail.min(height - view);
    (start + detail, detail)
}

fn sub_agent_badge(active: usize, total: usize, tick: usize, compact: bool) -> Vec<Span<'static>> {
    if total == 0 {
        return vec![Span::styled("0 sub-agents", theme::muted())];
    }
    let label = if compact {
        format!("/{total}")
    } else if total == 1 {
        "/1 sub-agent active".into()
    } else {
        format!("/{total} sub-agents active")
    };
    vec![
        Span::styled(
            if active > 0 {
                format!("{}{active}", pulse_mark(tick))
            } else {
                active.to_string()
            },
            if active > 0 {
                pulse(tick)
            } else {
                theme::muted()
            },
        ),
        Span::styled(label, theme::muted()),
    ]
}

#[derive(Default)]
pub(crate) struct ReviewLayout {
    width: u16,
    hunk: usize,
    columns: Vec<Vec<Line<'static>>>,
}

fn draw_review(
    frame: &mut Frame<'_>,
    file: &str,
    hunks: &[crate::app::changes::Hunk],
    at: usize,
    scroll: &mut usize,
    layout: &mut ReviewLayout,
) {
    let Some(hunk) = hunks.get(at) else {
        return;
    };
    let area = centered(frame.area(), 148, 36);
    frame.render_widget(Clear, area);
    let title = format!(
        "{file} · change {}/{} · {}",
        at + 1,
        hunks.len(),
        hunk.status
    );
    let block = popup_block(&title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [body, hint] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(inner);
    let split = body.width >= 90;
    let halves = Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)])
        .areas::<2>(body);
    let panes = if split {
        halves.as_slice()
    } else {
        std::slice::from_ref(&body)
    };
    if layout.width != body.width || layout.hunk != at || layout.columns.is_empty() {
        layout.width = body.width;
        layout.hunk = at;
        layout.columns = panes
            .iter()
            .enumerate()
            .map(|(col, pane)| {
                let mut lines = Vec::new();
                if split {
                    lines.push(Line::styled(
                        if col == 0 { "Before" } else { "After" },
                        theme::bold(),
                    ));
                }
                for (kind, value) in &hunk.lines {
                    let (mark, style) = match kind {
                        DiffKind::Add if !split || col == 1 => ("+ ", theme::added()),
                        DiffKind::Removed(_) if !split || col == 0 => ("- ", theme::removed()),
                        DiffKind::Hunk => ("@ ", theme::muted()),
                        DiffKind::Op => ("~ ", theme::muted()),
                        _ => continue,
                    };
                    lines.extend(text::wrap_hard(
                        &format!("{mark}{value}"),
                        usize::from(pane.width.max(1)),
                        style,
                        &[],
                    ));
                }
                lines
            })
            .collect();
    }
    let height = usize::from(body.height);
    let max = layout
        .columns
        .iter()
        .map(Vec::len)
        .max()
        .unwrap_or(0)
        .saturating_sub(height);
    *scroll = (*scroll).min(max);
    for (pane, lines) in panes.iter().zip(&layout.columns) {
        frame.render_widget(
            Paragraph::new(
                lines
                    .get(*scroll..)
                    .unwrap_or_default()
                    .iter()
                    .take(height)
                    .cloned()
                    .collect::<Vec<_>>(),
            ),
            *pane,
        );
    }
    frame.render_widget(
        Paragraph::new("←/→ change · ↑/↓ scroll · s ask in side chat · Enter source · Esc back")
            .style(theme::muted()),
        hint,
    );
}

fn connect_progress(tick: usize, label: &str) -> Line<'static> {
    let mut spans = Vec::from(chat_activity_letters(tick));
    spans.push(Span::styled(label.to_owned(), theme::muted()));
    Line::from(spans)
}

fn draw_connect(frame: &mut Frame<'_>, screen: Rect, tick: usize, dialog: &ConnectDialog) {
    let (title, lines) = match dialog {
        ConnectDialog::Reading => (
            "Connect a provider",
            vec![connect_progress(tick, " Checking providers and sign-ins…")],
        ),
        ConnectDialog::Working(id, stage) => (
            "Connect a provider",
            vec![
                connect_progress(
                    tick,
                    &match stage {
                        crate::app::connect::Stage::Install => {
                            format!(" Installing provider-{id}…")
                        }
                        crate::app::connect::Stage::Connect => format!(" Connecting {id}…"),
                    },
                ),
                Line::styled("Esc returns to chat while setup continues", theme::muted()),
            ],
        ),
        ConnectDialog::Install(id) => (
            "Add provider",
            vec![
                Line::from(format!(
                    "Add provider-{id} to the engine's Compose project?"
                )),
                Line::styled("Enter install and start · Esc cancel", theme::muted()),
            ],
        ),
        ConnectDialog::SignIn { command, .. } => (
            "Connect your CLI account",
            vec![
                Line::from("Use your existing login or sign in on the engine host."),
                Line::styled(*command, theme::accent()),
                Line::styled(
                    "Enter check login and load models · Esc return to chat",
                    theme::muted(),
                ),
            ],
        ),
        ConnectDialog::Key {
            provider,
            input,
            configured,
        } => {
            let mut lines = vec![
                Line::from(format!("API key for {provider}")),
                Line::styled(
                    "Uses the secrets worker (added if missing).",
                    theme::muted(),
                ),
            ];
            lines.push(Line::styled(
                if input.is_empty() {
                    "Type or paste a key".into()
                } else {
                    "•".repeat(input.chars().count().min(42))
                },
                theme::accent(),
            ));
            lines.push(Line::styled(
                if input.is_empty() && *configured {
                    "Enter check current configuration · Esc cancel"
                } else {
                    "Enter save to vault and connect · Esc cancel"
                },
                theme::muted(),
            ));
            ("Connect with API key", lines)
        }
        ConnectDialog::Error { message, .. } => (
            "Connection needs attention",
            vec![
                Line::from(message.as_str()),
                Line::styled("Enter retry · Esc return to chat", theme::muted()),
            ],
        ),
    };
    let area = centered(screen, 72, 9);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines)
            .block(popup_block(title))
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn draw_popup(frame: &mut Frame<'_>, app: &mut App) {
    let screen = frame.area();
    // The approvals popup clamps its argument scroll as it draws.
    if let Some(Popup::Approvals { key }) = &app.popup {
        let key = key.clone();
        draw_approvals(frame, screen, app, key.as_ref());
        return;
    }
    let Some(popup) = &mut app.popup else {
        return;
    };
    match popup {
        Popup::Review {
            file,
            hunks,
            at,
            scroll,
            layout,
            ..
        } => draw_review(frame, file, hunks, *at, scroll, layout),
        Popup::Connect(dialog) => draw_connect(frame, screen, app.spinner, dialog),
        Popup::Help => {
            let left = help_lines(HELP_LEFT);
            let right = help_lines(HELP_RIGHT);
            let height = left.len().max(right.len()) as u16 + 2;
            let area = centered(screen, 140, height);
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
            let two_lines =
                picker.purpose == crate::app::Purpose::Session && !picker.query.is_empty();
            let height = ((filtered.len() * if two_lines { 2 } else { 1 } + 4).clamp(6, 24)) as u16;
            let area = centered(screen, 90, height);
            frame.render_widget(Clear, area);
            let mut block = popup_block(&picker.title);
            if picker.purpose == crate::app::Purpose::Command {
                let ms = picker.opened.elapsed().as_millis().min(220) as u16;
                if ms < 220 {
                    let rgb = |from: u16, to: u16| ((from * (220 - ms) + to * ms) / 220) as u8;
                    block = block.border_style(Style::new().fg(ratatui::style::Color::Rgb(
                        rgb(100, 255),
                        rgb(95, 135),
                        rgb(85, 0),
                    )));
                }
            }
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
                        if picker.status.is_empty() {
                            "type to filter · ↑↓ or Ctrl-J/K · Enter chooses · Esc closes"
                        } else {
                            &picker.status
                        },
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
                    let mut details = Vec::new();
                    let mut label = vec![Span::raw(item.label.clone())];
                    if picker.purpose == crate::app::Purpose::Session {
                        let nodes = app.sub_agents.descendants(&item.value);
                        let active = nodes
                            .iter()
                            .filter(|n| app.sessions.status(&n.session_id) == Some("working"))
                            .count();
                        details = sub_agent_badge(active, nodes.len(), app.spinner, width < 54);
                        let waiting = nodes
                            .iter()
                            .filter(|n| app.sessions.awaiting(&n.session_id))
                            .count();
                        if waiting > 0 {
                            details.push(Span::styled(
                                format!(" · ? {waiting} waiting"),
                                theme::accent(),
                            ));
                        }
                        if !two_lines {
                            details.push(Span::styled(" · ", theme::muted()));
                        }
                    }
                    if !two_lines {
                        let sub_agent = matches!(
                            picker.purpose,
                            crate::app::Purpose::Tree | crate::app::Purpose::SubAgents
                        );
                        let (style, mark) = if sub_agent && item.detail == "working" {
                            (pulse(app.spinner), pulse_mark(app.spinner))
                        } else if sub_agent && item.detail == "awaiting answer" {
                            let style = match app
                                .sessions
                                .question_age(&item.value)
                                .map(|d| d.as_millis())
                            {
                                Some(100..=380) => theme::lit_accent(),
                                _ => theme::accent(),
                            };
                            if let Some((prefix, title)) = item.label.split_once('?') {
                                label = vec![
                                    Span::raw(prefix.to_owned()),
                                    Span::styled("?", style),
                                    Span::raw(title.to_owned()),
                                ];
                            }
                            (style, "")
                        } else {
                            (theme::muted(), "")
                        };
                        let room = width
                            .saturating_sub(spans_width(&details))
                            .saturating_sub(1)
                            / 2;
                        details.push(Span::styled(
                            format!(
                                "{mark}{} ",
                                truncate(&item.detail, room.saturating_sub(text::width(mark)))
                            ),
                            style,
                        ));
                    }
                    let title = headline(label, details, width);
                    if two_lines {
                        ListItem::new(vec![
                            title,
                            Line::styled(text::truncate(&item.detail, width), theme::muted()),
                        ])
                    } else {
                        ListItem::new(title)
                    }
                })
                .collect();
            let mut state = ListState::default().with_selected(Some(picker.sel));
            frame.render_stateful_widget(
                List::new(items).highlight_style(theme::selected().add_modifier(Modifier::BOLD)),
                list,
                &mut state,
            );
        }
        Popup::Detail {
            title,
            body,
            scroll,
            layout,
            entry,
            preview,
            ..
        } => {
            let area = centered(screen, 100, 32);
            frame.render_widget(Clear, area);
            let block = popup_block(title);
            let inner = block.inner(area);
            frame.render_widget(block, area);
            let [mut content, hint] =
                Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
            use crate::app::preview::Preview;
            match preview {
                Some(Preview::Loading(_)) => {
                    let [status, rest] =
                        Layout::vertical([Constraint::Length(1), Constraint::Min(0)])
                            .areas(content);
                    frame.render_widget(
                        Paragraph::new("Loading image…").style(theme::muted()),
                        status,
                    );
                    content = rest;
                }
                Some(Preview::Ready(_, image)) => {
                    // Keep the file information scrollable below the picture.
                    let lines = (body.lines().count() as u16).min(content.height / 4);
                    let [picture, details] =
                        Layout::vertical([Constraint::Min(0), Constraint::Length(lines)])
                            .areas(content);
                    if let Err(error) = image.render(frame, picture) {
                        *body = format!("Could not display image · {error}\n\n{body}");
                        layout.1.clear();
                        *preview = None;
                    } else {
                        content = details;
                    }
                }
                Some(Preview::WaitingForTerminal(_)) | None => {}
            }
            if layout.0 != content.width || layout.1.is_empty() {
                *layout = (
                    content.width,
                    text::wrap_hard(body, content.width as usize, theme::muted(), &[]),
                );
            }
            let lines = &layout.1;
            let limit = lines.len().saturating_sub(content.height as usize);
            *scroll = (*scroll).min(limit);
            let start = *scroll;
            frame.render_widget(
                Paragraph::new(
                    lines[start..(start + content.height as usize).min(lines.len())].to_vec(),
                ),
                content,
            );
            frame.render_widget(
                Paragraph::new(if entry.is_some() {
                    "↑↓ scroll · Enter source · Esc back"
                } else {
                    "↑↓ scroll · Esc back"
                }),
                hint,
            );
        }
        // Drawn above.
        Popup::Approvals { .. } => {}
        Popup::Confirm { message, .. } => {
            let area = centered(screen, 70, 6);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AskOption, AskQuestion, Entry, build_items};
    use serde_json::json;

    #[test]
    fn the_target_of_a_held_call_is_whole_at_any_width() {
        let held = |namespace: &str| -> Approval {
            serde_json::from_value(json!({
                "session_id": "s", "function_call_id": "c", "function_id": "shell::exec",
                "namespace": namespace, "implicit_namespace": "default",
            }))
            .unwrap()
        };
        let name = "customer-laptop-berlin";
        for width in [12, 38, 88] {
            let lines = target_lines(&held(name), width, "   ");
            let shown: String = lines.iter().map(|l| &*l.spans[1].content).collect();
            assert_eq!(shown, format!("runs in the namespace {name}"), "{width}");
            assert!(lines.iter().all(|line| line.width() <= width), "{width}");
        }
        assert!(target_lines(&held("default"), 88, "   ").is_empty());
    }

    #[test]
    fn connect_card_offers_enter_and_esc_only_from_the_field() {
        assert_eq!(
            connect_hint(true, Focus::Composer),
            (
                "Connect a model",
                "Enter connect provider · Esc browse sessions"
            )
        );
        assert_eq!(
            connect_hint(false, Focus::Composer),
            (
                "Model router unavailable",
                "Enter retry · Esc browse sessions"
            )
        );
    }

    #[test]
    fn connect_card_points_back_to_the_field_from_the_transcript_and_sidebar() {
        for focus in [Focus::Transcript, Focus::Sidebar] {
            assert_eq!(connect_hint(true, focus).1, "i back to the field");
            assert_eq!(connect_hint(false, focus).1, "i back to the field");
        }
    }

    #[test]
    fn tool_ticks_update_the_cached_heading_until_its_result_arrives() {
        let call: Entry = serde_json::from_value(json!({"entry_id":"a","message":{"role":"assistant","content":[{"type":"function_call","id":"c","function_id":"shell::exec","arguments":{"command":"cargo test"}}]}})).unwrap();
        let mut entries = vec![call];
        let layout = |entries: &[Entry]| {
            let mut lines = Vec::new();
            let mut headings = HashMap::new();
            for item in build_items(entries, true) {
                item_lines(&item, false, "", 48, &mut lines, &mut headings);
            }
            (lines, headings)
        };
        let (lines, headings) = layout(&entries);
        let heading = &headings[&0];
        let early = heading.render(lines[0].clone(), 0, Duration::from_secs(9), 48);
        let late = heading.render(lines[0].clone(), 2, Duration::from_secs(10), 48);
        assert_ne!(early.spans[1], late.spans[1]);
        assert!(!early.to_string().ends_with("9s"));
        assert!(late.to_string().contains("cargo test") && late.to_string().ends_with("10s"));
        for (error, mark) in [(false, "✓"), (true, "×")] {
            entries.truncate(1);
            entries.push(serde_json::from_value(json!({"entry_id":"r","message":{"role":"function_result","function_call_id":"c","is_error":error,"content":[]}})).unwrap());
            let (lines, headings) = layout(&entries);
            assert!(headings.is_empty());
            assert_eq!(lines[0].spans[1].content.trim(), mark);
        }
    }

    #[test]
    fn a_folded_group_counts_a_failed_call_whose_result_was_elided() {
        let call = |key: &str, is_error: bool, elided: bool| CallView {
            key: key.to_string(),
            entry_id: "a".to_string(),
            function_id: "coder::read-file".to_string(),
            description: None,
            arguments: json!({"path":"src/lib.rs"}),
            elided: false,
            result: Some(crate::model::CallResult {
                entry_id: format!("{key}-result"),
                is_error,
                text: String::new(),
                details: Value::Null,
                elided,
            }),
        };
        let calls = [call("read", false, false), call("lost", true, true)];
        let mut lines = Vec::new();
        group_lines(&calls, false, "", 80, &mut lines, &mut HashMap::new());
        assert!(lines[0].to_string().contains("1 failed"));
    }

    #[test]
    fn opened_pane_highlights_only_the_divider_in_both_layouts() {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 18)).unwrap();
        for vertical in [true, false] {
            let side = Rect::new(2, 1, 32, 15);
            terminal
                .draw(|frame| {
                    frame.render_widget(
                        Block::default()
                            .borders(Borders::LEFT | Borders::TOP)
                            .title(" Side "),
                        side,
                    );
                    draw_divider_light(frame, side, vertical, Duration::from_millis(420));
                })
                .unwrap();
            let buf = terminal.backend().buffer();
            let lit: Vec<_> = buf
                .area
                .positions()
                .filter(|&p| buf[p].fg == theme::lit_accent().fg.unwrap())
                .collect();
            assert_eq!(lit.len(), 1);
            let cell = &buf[lit[0]];
            assert!(if vertical {
                matches!(cell.symbol(), "│" | "┃")
            } else {
                matches!(cell.symbol(), "─" | "━")
            });
            assert_eq!(
                if vertical { lit[0].x } else { lit[0].y },
                if vertical { side.x } else { side.y }
            );
        }
        let mut highlight = Highlight::Pending;
        assert!(!highlight.playing());
        assert!(highlight.elapsed().is_some());
        assert!(highlight.playing());
        highlight = Highlight::Playing(Instant::now() - Highlight::DURATION);
        assert_eq!(highlight.elapsed(), None);
        assert!(!highlight.playing());
    }

    #[test]
    fn a_request_that_fits_is_shown_whole_without_argument_scroll() {
        // Lines 4..8 in a 10-line view, with a stale argument scroll.
        assert_eq!(approvals_scroll(Some((4, 8)), 10, 5), (0, 0));
    }

    #[test]
    fn a_tall_request_scrolls_its_arguments_up_to_its_last_screenful() {
        // Lines 2..22 in a 5-line view: at most 15 lines of argument scroll.
        assert_eq!(
            (
                approvals_scroll(Some((2, 22)), 5, 3),
                approvals_scroll(Some((2, 22)), 5, 99)
            ),
            ((5, 3), (17, 15))
        );
    }

    fn ask_card(multi_select: bool, options: Vec<AskOption>) -> AskState {
        let checked = vec![false; options.len()];
        AskState {
            call_id: "call-1".into(),
            questions: vec![AskQuestion {
                header: "Run".into(),
                question: "Run the command?".into(),
                multi_select,
                options,
            }],
            index: 0,
            sel: 0,
            checked,
            answers: Vec::new(),
            typing_other: false,
        }
    }

    fn option(label: &str, description: Option<&str>) -> AskOption {
        AskOption {
            label: label.into(),
            description: description.map(str::to_string),
        }
    }

    fn ask_rows(ask: &AskState, width: usize) -> Vec<String> {
        ask_lines(ask, width)
            .0
            .iter()
            .map(|l| l.to_string())
            .collect()
    }

    fn drawn_rows(ask: &AskState, width: u16, height: u16) -> Vec<String> {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| draw_ask(frame, frame.area(), ask))
            .unwrap();
        let buf = terminal.backend().buffer();
        (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    #[test]
    fn a_long_description_fills_at_most_its_rows_under_the_label() {
        let label = format!("Label {}", "y".repeat(44));
        assert_eq!(label.len(), 50);
        let long_words = format!("{} ", "w".repeat(30)).repeat(12);
        for description in ["a ".repeat(100), long_words] {
            let ask = ask_card(false, vec![option(&label, Some(&description))]);
            let lines = ask_rows(&ask, 60);
            let first = lines
                .iter()
                .position(|l| l.starts_with("› 1. Label"))
                .unwrap();
            let other = lines
                .iter()
                .position(|l| l == "  Other — type the answer")
                .unwrap();
            // The label alone fits one row at this width.
            assert_eq!(other - first, 1 + ASK_DESCRIPTION_ROWS, "{lines:#?}");
            assert!(lines[other - 1].ends_with('…'), "{lines:#?}");
            for line in &lines[first..other] {
                assert!(text::width(line) <= 60, "{line:?}");
            }
        }
    }

    #[test]
    fn a_long_label_keeps_three_whole_description_rows_under_it() {
        let label = format!("Label {}", "z".repeat(74));
        assert_eq!(label.len(), 80);
        let description = format!("{}ENDWORD", "word ".repeat(39));
        assert!(description.len() >= 200);
        let ask = ask_card(false, vec![option(&label, Some(&description))]);
        let lines = ask_rows(&ask, 88);
        assert!(lines.concat().contains("word ENDWORD"), "{lines:#?}");
        assert!(!lines.concat().contains('…'), "{lines:#?}");
    }

    #[test]
    fn the_selected_option_stays_on_a_card_taller_than_its_area() {
        let names = ["Alpha", "Bravo", "Charlie", "Delta"];
        let description = "the longer part of this choice explained ".repeat(5);
        let options = names
            .iter()
            .map(|name| option(&format!("{name:<50}"), Some(&description)))
            .collect();
        let mut ask = ask_card(false, options);
        assert!(ask_height(&ask, 78) > 12);
        for sel in 0..=names.len() {
            ask.sel = sel;
            let drawn = drawn_rows(&ask, 80, 12).concat();
            let want = names.get(sel).copied().unwrap_or("Other — type the answer");
            assert!(drawn.contains(want), "{sel}: {drawn}");
        }
    }

    #[test]
    fn a_card_that_fits_its_area_is_drawn_unscrolled() {
        let mut ask = ask_card(
            false,
            vec![option("Yes", Some("Run it once")), option("No", None)],
        );
        ask.sel = 2;
        let height = ask_height(&ask, 78);
        let drawn = drawn_rows(&ask, 80, height);
        let body: Vec<String> = drawn[1..drawn.len() - 1]
            .iter()
            .map(|row| {
                row.chars()
                    .skip(1)
                    .take(78)
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect();
        assert_eq!(body, ask_rows(&ask, 78));
    }

    #[test]
    fn a_description_that_fits_stays_on_its_option_line() {
        let ask = ask_card(
            false,
            vec![option("Yes", Some("Run it once")), option("No", None)],
        );
        assert_eq!(ask_height(&ask, 80), 9);
        let lines: Vec<String> = ask_rows(&ask, 80);
        assert!(
            lines.iter().any(|l| l == "› 1. Yes — Run it once"),
            "{lines:#?}"
        );
    }

    #[test]
    fn a_cut_option_name_shows_its_whole_rest_on_the_card() {
        let head = "Yes, and don't ask again for commands that start with `";
        let label = format!("{head}{}…", "x".repeat(79 - head.len()));
        assert_eq!(text::width(&label), 80);
        let description = format!(
            "…{} ENDMARK",
            "and the rest of the prefix that did not fit on the label row ".repeat(2)
        );
        for multi_select in [false, true] {
            let ask = ask_card(
                multi_select,
                vec![option(&label, Some(&description)), option("No", None)],
            );
            let lines: Vec<String> = ask_rows(&ask, 88);
            assert!(lines.concat().contains("ENDMARK"), "{lines:#?}");
            let (first_mark, second_mark, indent) = if multi_select {
                ("› [ ] Yes", "  [ ] No", 6)
            } else {
                ("› 1. Yes", "  2. No", 5)
            };
            let first = lines
                .iter()
                .position(|l| l.starts_with(first_mark))
                .unwrap();
            let second = lines.iter().position(|l| l == second_mark).unwrap();
            assert!(second > first + 1, "{lines:#?}");
            for row in &lines[first + 1..second] {
                assert!(row.starts_with(&" ".repeat(indent)), "{row:?}");
                assert!(!row.starts_with(&" ".repeat(indent + 1)), "{row:?}");
            }
            assert!(lines.last().unwrap().starts_with("j/k"), "{lines:#?}");
            assert_eq!(
                ask_height(&ask, 88) as usize,
                ask_lines(&ask, 88).0.len() + 2
            );
        }
    }

    #[test]
    fn a_huge_multiline_native_description_is_capped_and_keeps_the_hint() {
        let description = "a long line of words from the model\n".repeat(56);
        assert!(description.len() >= 2000);
        let ask = ask_card(false, vec![option("Go", Some(&description))]);
        let lines: Vec<String> = ask_rows(&ask, 60);
        let first = lines.iter().position(|l| l.starts_with("› 1. Go")).unwrap();
        let other = lines
            .iter()
            .position(|l| l == "  Other — type the answer")
            .unwrap();
        assert_eq!(other - first, 1 + ASK_DESCRIPTION_ROWS, "{lines:#?}");
        assert!(lines[other - 1].ends_with('…'), "{lines:#?}");
        assert_eq!(other, lines.len() - 3, "{lines:#?}");
        assert!(lines.last().unwrap().starts_with("j/k"), "{lines:#?}");
        for line in &lines[..lines.len() - 1] {
            assert!(!line.contains('\n'), "{line:?}");
            assert!(text::width(line) <= 60, "{line:?}");
        }
    }
}
