//! The full-screen III mark shown once when the terminal UI opens.

use std::time::Duration;

use crossterm::event::{Event, KeyEventKind, MouseEvent, MouseEventKind};
use crossterm::style::Colored;
use ratatui::Frame;
use ratatui::style::{Color, Modifier, Style};

pub const FRAME_TIME: Duration = Duration::from_millis(33);
const FADE: Duration = Duration::from_millis(550);
const HOLD: Duration = Duration::from_millis(1000);
const CAP_STEP_MS: u32 = 150;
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

    let height = area.height.div_ceil(3).min(15).min((area.width / 6).max(1));
    let radius = height.min(area.width.saturating_sub(3) / 6);
    let pitch = 2 * radius + 1;
    let width = (3 * pitch).min(area.width);
    let left = area.x + (area.width - width) / 2;
    let top = area.y + (area.height - height) / 2;
    let monochrome = Colored::ansi_color_disabled_memoized();
    let visible_at = if monochrome { 0.16 } else { 0.025 };
    let cap_height = height.div_ceil(6);
    let cap_radius = 3 * radius / 4;
    let stem_radius = radius / 3;
    let elapsed_ms = elapsed.as_millis() as u32;
    for col in 0..width {
        let distance = (col % pitch).abs_diff(radius);
        // Stagger the columns so their letters descend at slightly different speeds.
        let phase = u32::from(grain(col, 0));
        let shift = ((elapsed_ms + phase) / (130 + phase / 4)) as u16;
        // Each I starts its horizontal motion one third of a step apart.
        let cap_shift =
            ((elapsed_ms + u32::from(col / pitch) * CAP_STEP_MS / 3) / CAP_STEP_MS) as u16;
        for row in 0..height {
            let end_distance = row.min(height - 1 - row);
            let in_cap = end_distance < cap_height;
            let row_radius = if in_cap { cap_radius } else { stem_radius };
            if distance > row_radius {
                continue;
            }
            let outline = end_distance == 0
                || distance == row_radius
                || (end_distance + 1 == cap_height && distance > stem_radius);
            let seed = grain(col, row);
            let variation = f32::from(seed) / 255.0;
            let threshold = 0.06 + 0.48 * variation * variation;
            let glyph = if in_cap {
                let source_col = if row < cap_height {
                    col.wrapping_sub(cap_shift)
                } else {
                    col.wrapping_add(cap_shift)
                };
                grain(source_col, row)
            } else if outline {
                seed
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
            let letter = if height == 1 {
                "i"
            } else {
                LETTERS[usize::from(glyph) % LETTERS.len()]
            };
            cell.set_symbol(letter);
            if !monochrome {
                cell.set_fg(ink(light));
            } else if light < 0.5 {
                cell.set_style(paper.add_modifier(Modifier::DIM));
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
    fn caps_scroll_in_opposite_directions_while_each_i_keeps_its_shape() {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(96, 32)).unwrap();
        let mut frame_at = |elapsed| {
            terminal.draw(|frame| draw(frame, elapsed)).unwrap();
            terminal.backend().buffer().clone()
        };
        let first = frame_at(FADE);
        let later = frame_at(FADE + Duration::from_millis(CAP_STEP_MS.into()));
        for center in [24_u16, 47, 70] {
            for y in 10..=20 {
                let cap = !(12..=18).contains(&y);
                let half_width = if cap { 8 } else { 3 };
                let mut moved = false;
                for x in center - 11..=center + 11 {
                    let distance = center.abs_diff(x);
                    let occupied = distance <= half_width;
                    assert_eq!(first[(x, y)].symbol() != " ", occupied);
                    assert_eq!(later[(x, y)].symbol() != " ", occupied);
                    if !occupied {
                        continue;
                    }
                    if cap {
                        let source = if y < 12 { x - 1 } else { x + 1 };
                        if center.abs_diff(source) <= half_width {
                            assert_eq!(later[(x, y)].symbol(), first[(source, y)].symbol());
                        }
                    }
                    moved |= first[(x, y)].symbol() != later[(x, y)].symbol();
                }
                assert!(moved, "no moving letters at center {center}, row {y}");
            }
        }
    }
}
