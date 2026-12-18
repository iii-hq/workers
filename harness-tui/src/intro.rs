//! The lowercase iii mark shown once when the terminal UI opens.

use std::time::Duration;

use crossterm::event::{Event, KeyEventKind, MouseEvent, MouseEventKind};
use crossterm::style::Colored;
use ratatui::Frame;
use ratatui::style::{Color, Modifier, Style};

pub const FRAME_TIME: Duration = Duration::from_millis(33);
const FADE: Duration = Duration::from_millis(550);
const HOLD: Duration = Duration::from_millis(1000);
const DOT_STEP_MS: u32 = 150;
pub const DURATION: Duration = FADE.saturating_add(HOLD).saturating_add(FADE);
const BACKGROUND: (u8, u8, u8) = (34, 39, 51);
const AMBER: (u8, u8, u8) = (239, 172, 115);
const LETTERS: [&str; 8] = ["i", "h", "a", "r", "n", "e", "s", "i"];

fn opacity(elapsed: Duration) -> f32 {
    let ramp = elapsed.min(DURATION.saturating_sub(elapsed)).min(FADE);
    let t = ramp.as_secs_f32() / FADE.as_secs_f32();
    t * t * (3.0 - 2.0 * t)
}

pub fn dismisses(event: &Event) -> bool {
    matches!(event, Event::Key(key) if key.kind != KeyEventKind::Release)
        || matches!(
            event,
            Event::Paste(_)
                | Event::Mouse(MouseEvent {
                    kind: MouseEventKind::Down(_),
                    ..
                })
        )
}

/// A repeatable sample for each position keeps the fade and the letter streams stable.
fn grain(x: u16, y: u16) -> u8 {
    let seed =
        (u32::from(x) + 1).wrapping_mul(0x9E37_79B1) ^ (u32::from(y) + 1).wrapping_mul(0x85EB_CA77);
    let mixed = (seed ^ (seed >> 16)).wrapping_mul(0x85EB_CA6B);
    (mixed >> 24) as u8
}

fn ink(light: f32) -> Color {
    let blend = |from: u8, to: u8| {
        (f32::from(from) + light * (f32::from(to) - f32::from(from))).round() as u8
    };
    Color::Rgb(
        blend(BACKGROUND.0, AMBER.0),
        blend(BACKGROUND.1, AMBER.1),
        blend(BACKGROUND.2, AMBER.2),
    )
}

pub fn draw(frame: &mut Frame<'_>, elapsed: Duration) {
    let area = frame.area();
    let buf = frame.buffer_mut();
    let paper = Style::new().bg(Color::Rgb(BACKGROUND.0, BACKGROUND.1, BACKGROUND.2));
    buf.set_style(area, paper);
    let opacity = opacity(elapsed);
    if area.is_empty() || opacity == 0.0 {
        return;
    }

    // https://iii.dev/favicon-white.svg uses an 8 × 8 grid. Each i is two
    // units wide, with a two-unit dot and one unit of space above its stem.
    // Two terminal columns approximate the physical width of one row.
    let height = area.height.div_ceil(2).min(16).min(area.width / 2);
    let compact = height < 4;
    let (width, height) = if compact {
        (area.width.min(3), 1)
    } else {
        (2 * height, height)
    };
    let left = area.x + (area.width - width) / 2;
    let top = area.y + (area.height - height) / 2;
    let monochrome = Colored::ansi_color_disabled_memoized();
    let visible_at = if monochrome { 0.16 } else { 0.025 };
    let stroke = ((width + 2) / 4).max(1);
    let dot_height = (height + 2) / 4;
    let stem_top = ((3 * height + 4) / 8).max(dot_height + 1);
    let elapsed_ms = elapsed.as_millis() as u32;
    for letter in 0..width.min(3) {
        let start = if compact {
            letter
        } else {
            letter * (width - stroke) / 2
        };
        let dot_shift = ((elapsed_ms + u32::from(letter) * DOT_STEP_MS / 3) / DOT_STEP_MS) as u16;
        for col in start..start + stroke {
            let phase = u32::from(grain(col, 0));
            let shift = ((elapsed_ms + phase) / (130 + phase / 4)) as u16;
            for row in 0..height {
                let dot = row < dot_height || compact;
                if !dot && row < stem_top {
                    continue;
                }
                let outline = col == start
                    || col + 1 == start + stroke
                    || row == 0
                    || row + 1 == dot_height
                    || row == stem_top
                    || row + 1 == height;
                let seed = grain(col, row);
                let variation = f32::from(seed) / 255.0;
                let threshold = 0.06 + 0.48 * variation * variation;
                let glyph = if dot {
                    grain(col.wrapping_sub(dot_shift), row)
                } else {
                    grain(col, row.wrapping_sub(shift))
                };
                let brightness = if outline {
                    0.90 + 0.10 * variation
                } else {
                    0.44 + 0.34 * f32::from(glyph) / 255.0
                };
                let light = (opacity - threshold) / (1.0 - threshold) * brightness;
                if light < visible_at {
                    continue;
                }
                let cell = &mut buf[(left + col, top + row)];
                let symbol = if compact {
                    "i"
                } else {
                    LETTERS[usize::from(glyph) % LETTERS.len()]
                };
                cell.set_symbol(symbol);
                if !monochrome {
                    cell.set_fg(ink(light));
                } else if light < 0.5 {
                    cell.set_style(paper.add_modifier(Modifier::DIM));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_fades_symmetrically_and_finishes_on_time() {
        assert_eq!(opacity(Duration::ZERO), 0.0);
        assert_eq!(opacity(FADE / 2), 0.5);
        assert_eq!(opacity(FADE + HOLD / 2), 1.0);
        assert_eq!(opacity(DURATION - FADE / 2), 0.5);
        assert_eq!(opacity(DURATION), 0.0);
    }

    #[test]
    fn small_letters_emerge_gradually_and_fade_back_to_blank() {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        let mut letters_at = |elapsed| {
            terminal.draw(|frame| draw(frame, elapsed)).unwrap();
            let buffer = terminal.backend().buffer();
            buffer
                .area
                .positions()
                .filter(|&pos| {
                    let symbol = buffer[pos].symbol();
                    assert!(symbol == " " || LETTERS.contains(&symbol));
                    symbol != " "
                })
                .collect::<Vec<_>>()
        };
        let emerging = letters_at(FADE / 2);
        let peak = letters_at(FADE);
        assert!(!emerging.is_empty() && emerging.len() < peak.len());
        assert!(emerging.iter().all(|pos| peak.contains(pos)));
        let receding = letters_at(DURATION - FADE / 2);
        assert!(!receding.is_empty() && receding.len() < peak.len());
        assert!(letters_at(DURATION).is_empty());
    }

    #[test]
    fn favicon_proportions_and_gaps_stay_fixed_while_dots_and_stems_move() {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(96, 32)).unwrap();
        let mut frame_at = |elapsed| {
            terminal.draw(|frame| draw(frame, elapsed)).unwrap();
            terminal.backend().buffer().clone()
        };
        let first = frame_at(FADE);
        let later = frame_at(FADE + Duration::from_millis(300));
        for pos in first.area.positions() {
            let occupied =
                matches!(pos.x, 32..=39 | 44..=51 | 56..=63) && matches!(pos.y, 8..=11 | 14..=23);
            assert_eq!(first[pos].symbol() != " ", occupied);
            assert_eq!(later[pos].symbol() != " ", occupied);
        }
        for left in [32, 44, 56] {
            for row in (8..12).chain(14..24) {
                assert!(
                    (left..left + 8).any(|x| first[(x, row)].symbol() != later[(x, row)].symbol()),
                    "no moving letters at {left}, {row}"
                );
            }
        }
    }

    #[test]
    fn tiny_terminals_show_as_many_lowercase_letters_as_fit() {
        for (width, height) in [(2, 3), (3, 1), (21, 2)] {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
            terminal.draw(|frame| draw(frame, FADE)).unwrap();
            let buf = terminal.backend().buffer();
            let visible: String = buf.area.positions().map(|p| buf[p].symbol()).collect();
            assert_eq!(visible.trim(), &"iii"[..usize::from(width.min(3))]);
        }
    }
}
