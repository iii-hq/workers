//! The palette: the console's schematic look, reduced to what a terminal
//! renders everywhere — one warm accent, neutral grays, and state colors.

use ratatui::style::{Color, Modifier, Style};

pub const ACCENT: Color = Color::Indexed(208);
pub const OK: Color = Color::Green;
pub const WARN: Color = Color::Yellow;
pub const ERROR: Color = Color::Red;
pub const INFO: Color = Color::Cyan;
pub const MUTED: Color = Color::Indexed(245);
pub const FAINT: Color = Color::Indexed(240);
pub const SELECTED_BG: Color = Color::Indexed(237);
pub const CODE_BG: Color = Color::Indexed(235);
pub const USER: Color = Color::Indexed(75);

pub fn accent() -> Style {
    Style::new().fg(ACCENT)
}

pub fn lit_accent() -> Style {
    Style::new()
        .fg(Color::Rgb(255, 203, 140))
        .add_modifier(Modifier::BOLD)
}

pub fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

pub fn muted() -> Style {
    Style::new().fg(MUTED)
}

pub fn faint() -> Style {
    Style::new().fg(FAINT)
}

pub fn code() -> Style {
    Style::new().fg(Color::Indexed(223)).bg(CODE_BG)
}

/// An added line of a diff.
pub fn added() -> Style {
    Style::new().fg(Color::Indexed(157)).bg(Color::Indexed(22))
}

/// A removed line of a diff.
pub fn removed() -> Style {
    Style::new().fg(Color::Indexed(217)).bg(Color::Indexed(52))
}

pub fn selected() -> Style {
    Style::new().bg(SELECTED_BG)
}

pub fn border(focused: bool) -> Style {
    if focused {
        Style::new().fg(ACCENT)
    } else {
        Style::new().fg(FAINT)
    }
}

/// Color of a session or turn status word.
pub fn status(status: &str) -> Style {
    match status {
        "working" | "running" | "pending" => Style::new().fg(WARN),
        "error" | "failed" => Style::new().fg(ERROR),
        "done" | "ok" | "completed" => Style::new().fg(OK),
        _ => muted(),
    }
}
